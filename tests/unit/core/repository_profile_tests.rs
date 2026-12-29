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
fn preserve_accepted_enforces_target_map_monotonicity() {
    let cmds = multi_target_commands();
    let accepted = multi_target_contract();

    // Weakening accepted targets must fail closed unconditionally.
    for defect in [
        "remove-target",
        "remove-command",
        "remove-depends-on",
        "narrow-shared-inputs",
        "remove-platform",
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
            "remove-platform" => {
                candidate
                    .targets
                    .get_mut("macos")
                    .unwrap()
                    .platforms
                    .clear();
                candidate
                    .targets
                    .get_mut("macos")
                    .unwrap()
                    .platforms
                    .push("linux-x86_64".into());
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

    // Additive target expansions are strictly monotonic and allowed.
    for additive in ["add-platform", "expand-shared-inputs", "add-target"] {
        let mut candidate = accepted.clone();
        match additive {
            "add-platform" => {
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
        preserve_accepted(&cmds, Some(&candidate), &cmds, Some(&accepted))
            .unwrap_or_else(|e| panic!("additive target change {additive} must succeed: {e}"));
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
                    environment: BTreeMap::new(),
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
                    environment: BTreeMap::new(),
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
                        environment: BTreeMap::new(),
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
fn preserve_accepted_enforces_platform_monotonicity_and_allows_additive_platform_and_check() {
    let accepted_commands = commands();
    let accepted = per_platform_contract();
    preserve_accepted(
        &accepted_commands,
        Some(&accepted),
        &accepted_commands,
        Some(&accepted),
    )
    .unwrap();

    // Weakening or mutating existing platform declarations fails closed unconditionally.
    for change in [
        "remove-platform",
        "modify-program",
        "modify-toolchain",
        "switch-to-single",
        "shrink-timeout",
    ] {
        let mut candidate = accepted.clone();
        let exec = candidate.executions.get_mut("lint").unwrap();
        match change {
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
            "shrink-timeout" => {
                exec.timeout_seconds = exec.timeout_seconds.saturating_sub(1);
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

    // Adding a new platform key while preserving every accepted platform entry is strictly additive and allowed!
    let mut added_platform = accepted.clone();
    added_platform
        .executions
        .get_mut("lint")
        .unwrap()
        .platforms
        .insert(
            "macos-x86_64".into(),
            PlatformExecution {
                program: "/nix/store/cccc-shellcheck/bin/shellcheck".into(),
                toolchain_files: BTreeMap::from([(
                    "shellcheck".into(),
                    "/nix/store/cccc-shellcheck/bin/shellcheck".into(),
                )]),
                environment: BTreeMap::new(),
            },
        );
    added_platform.reviewed_commands_digest =
        command_contract_digest(&accepted_commands, &added_platform).unwrap();
    preserve_accepted(
        &accepted_commands,
        Some(&added_platform),
        &accepted_commands,
        Some(&accepted),
    )
    .expect("adding a new platform key must be allowed");

    // Switching an accepted single-platform contract to per-platform WITHOUT preserving
    // the exact accepted (program, toolchain_files) still fails closed.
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

#[test]
fn platform_scoped_environment_preserves_legacy_digest_and_merges_over_top_level() {
    use crate::core::native_proof::NativePlatform;

    // 1. Empty `PlatformExecution::environment` omits the field from JSON serialization
    //    so existing `command_contract_digest` values remain byte-identical (#2597).
    let base_contract = per_platform_contract();
    let serialized_platforms =
        serde_json::to_string(&base_contract.executions["lint"].platforms).unwrap();
    assert!(
        !serialized_platforms.contains("environment"),
        "empty platform environment must be omitted from serialization: {serialized_platforms}"
    );
    let baseline_digest = command_contract_digest(&commands(), &base_contract).unwrap();
    assert_eq!(baseline_digest, base_contract.reviewed_commands_digest);

    // 2. Adding a platform-scoped `PATH` changes `command_contract_digest` and
    //    merges over top-level `RepositoryExecution::environment`.
    let mut with_env = base_contract.clone();
    let lint_exec = with_env.executions.get_mut("lint").unwrap();
    lint_exec.environment.insert("LANG".into(), "C".into());
    lint_exec
        .environment
        .insert("PATH".into(), "/fallback/bin".into());
    lint_exec
        .platforms
        .get_mut("macos-aarch64")
        .unwrap()
        .environment
        .insert("PATH".into(), "/opt/homebrew/opt/rust/bin".into());
    lint_exec
        .platforms
        .get_mut("linux-x86_64")
        .unwrap()
        .environment
        .insert("PATH".into(), "/usr/bin:/bin".into());

    let env_digest = command_contract_digest(&commands(), &with_env).unwrap();
    assert_ne!(env_digest, baseline_digest);
    with_env.reviewed_commands_digest = env_digest;

    let mac_env = with_env.executions["lint"]
        .resolve_environment_for_platform(NativePlatform::MacosAarch64)
        .unwrap();
    assert_eq!(mac_env["PATH"], "/opt/homebrew/opt/rust/bin");
    assert_eq!(mac_env["LANG"], "C");

    let linux_env = with_env.executions["lint"]
        .resolve_environment_for_platform(NativePlatform::LinuxX86_64)
        .unwrap();
    assert_eq!(linux_env["PATH"], "/usr/bin:/bin");
    assert_eq!(linux_env["LANG"], "C");

    // 3. Mutating an accepted platform's environment fails preserve_accepted monotonicity.
    let mut mutated_env = with_env.clone();
    mutated_env
        .executions
        .get_mut("lint")
        .unwrap()
        .platforms
        .get_mut("macos-aarch64")
        .unwrap()
        .environment
        .insert("PATH".into(), "/tmp/untrusted".into());
    mutated_env.reviewed_commands_digest =
        command_contract_digest(&commands(), &mutated_env).unwrap();
    let err = preserve_accepted(
        &commands(),
        Some(&mutated_env),
        &commands(),
        Some(&with_env),
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
        "{err}"
    );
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
    fn unreferenced_scripts_and_manifests_adjudicate_base_verifier_intact_2294_1949() {
        let (dir, base_sha, base_digest, cmds, repo_contract) = clack_style_swift_repo();
        let root = dir.path();

        fs::write(root.join("scripts/Info.plist"), "<string>0.9.18</string>\n").unwrap();
        fs::write(
            root.join("scripts/release-app.sh"),
            "#!/bin/sh\nbash ./scripts/package-dmg.sh\n",
        )
        .unwrap();
        fs::write(root.join("scripts/package-dmg.sh"), "#!/bin/sh\necho dmg\n").unwrap();
        fs::write(root.join("Dockerfile"), "FROM swift:6.0\n").unwrap();
        fs::write(
            root.join("package.json"),
            "{\"name\":\"helper-tools\",\"version\":\"1.0.0\"}\n",
        )
        .unwrap();
        let head_sha = commit_all(
            root,
            "chore(release): update unreferenced scripts and manifests",
        );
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
            let mode = verify_accepted_transition_mode(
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
            .expect("unreferenced scripts and manifests must pass autonomously");
            assert_eq!(mode, TransitionExecutionMode::BaseVerifierIntact);
        }
    }

    #[test]
    fn bwr_432_433_and_dual_root_verifier_closure_adjudication_2294_1949() {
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
            "name: CI\non: [pull_request]\njobs:\n  check:\n    runs-on: ubuntu-latest\n    steps:\n      - run: node scripts/check-syntax.mjs\n      - run: python3 scripts/check-native.py\n",
        )
        .unwrap();
        fs::write(
            root.join(".github/workflows/deploy-web.yml"),
            "name: Deploy Web\non: [push]\njobs:\n  deploy:\n    runs-on: ubuntu-latest\n    steps:\n      - run: node scripts/build-web-distribution.mjs\n",
        )
        .unwrap();
        fs::write(
            root.join("scripts/check-syntax.mjs"),
            "import { lint } from './syntax-helper.mjs';\nconst dirs = ['dist', 'scripts'];\nlint(dirs);\n",
        )
        .unwrap();
        fs::write(
            root.join("scripts/syntax-helper.mjs"),
            "export function lint(dirs) { return dirs.length > 0; }\n",
        )
        .unwrap();
        fs::write(
            root.join("scripts/check-native.py"),
            "import native_helper\nFIXTURES = ['voice-worker.mjs']\nassert native_helper.ok()\n",
        )
        .unwrap();
        fs::write(
            root.join("scripts/native_helper.py"),
            "def ok():\n    return True\n",
        )
        .unwrap();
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
        let base_sha = commit_all(root, "chore: BWR baseline");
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
                timeout_seconds: 60,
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
                timeout_seconds: 60,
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

        // Case A (BWR #432/#433): Editing unreferenced product scripts AND ci_only deploy workflow
        // adjudicates autonomously as BaseVerifierIntact with ZERO human ceremony!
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
        fs::write(
            root.join(".github/workflows/deploy-web.yml"),
            "name: Deploy Web\non: [push]\njobs:\n  deploy:\n    runs-on: ubuntu-latest\n    steps:\n      - run: node scripts/build-web-distribution.mjs --prod\n",
        )
        .unwrap();
        let routine_head = commit_all(
            root,
            "feat(bwr): update voice-worker, build-web, and ci_only deploy",
        );
        let routine_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let mode = verify_accepted_transition_mode(
            root,
            &base_sha,
            &routine_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: routine_digest,
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .expect("BWR #432/#433 scenario must pass autonomously");
        assert_eq!(mode, TransitionExecutionMode::BaseVerifierIntact);

        // Case B: Editing direct proof script (scripts/check-native.py) triggers DualRootRequired!
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("scripts/check-native.py"),
            "import native_helper\nassert native_helper.ok()\n",
        )
        .unwrap();
        let native_head = commit_all(root, "chore: edit direct verifier check-native.py");
        let native_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let mode = verify_accepted_transition_mode(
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
        .expect("direct verifier edit must adjudicate to DualRootRequired");
        assert_eq!(
            mode,
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths: BTreeSet::from(["scripts/check-native.py".to_string()]),
                overlay_package_json_scripts: false,
                applied_contract_transitions: Vec::new(),
            }
        );

        // Case C: Editing statically imported JS sibling helper (scripts/syntax-helper.mjs) triggers DualRootRequired!
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("scripts/syntax-helper.mjs"),
            "export function lint() { return true; }\n",
        )
        .unwrap();
        let helper_head = commit_all(root, "chore: edit imported JS sibling syntax-helper.mjs");
        let helper_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let mode = verify_accepted_transition_mode(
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
        .expect("imported JS sibling edit must adjudicate to DualRootRequired");
        assert_eq!(
            mode,
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths: BTreeSet::from(["scripts/syntax-helper.mjs".to_string()]),
                overlay_package_json_scripts: false,
                applied_contract_transitions: Vec::new(),
            }
        );

        // Case D: Editing Python sibling import (`import native_helper` -> scripts/native_helper.py) triggers DualRootRequired!
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("scripts/native_helper.py"),
            "def ok():\n    return True # tampered\n",
        )
        .unwrap();
        let py_helper_head = commit_all(root, "chore: edit Python sibling native_helper.py");
        let py_helper_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let mode = verify_accepted_transition_mode(
            root,
            &base_sha,
            &py_helper_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: py_helper_digest,
            }),
            &cmds,
            &cmds,
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .expect("imported Python sibling edit must adjudicate to DualRootRequired");
        assert_eq!(
            mode,
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths: BTreeSet::from(["scripts/native_helper.py".to_string()]),
                overlay_package_json_scripts: false,
                applied_contract_transitions: Vec::new(),
            }
        );
    }

    #[test]
    fn darkmatter_2294_stale_base_digest_and_additive_ci_only_release_workflow_adjudicate_autonomously()
     {
        let (dir, _prior_sha, stale_base_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        // Base advances with Cargo.toml dependency bump leaving stale_base_digest on main.
        fs::write(
            root.join("Cargo.toml"),
            cargo_toml("darkmatter", "0.2.0", "tokio = \"1.0\"\n"),
        )
        .unwrap();
        let base_sha = commit_all(root, "chore(main): stale reviewed_sources_digest on base");
        let (cmds, accepted_contract) = dactyl_contract();

        // Candidate adds a brand new `.github/workflows/release.yml` declared `ci_only = true`
        // AND reconciles `reviewed_sources_digest` + `reviewed_commands_digest`!
        fs::write(
            root.join(".github/workflows/release.yml"),
            "name: Release\non:\n  push:\n    tags: ['v*']\njobs:\n  publish:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo publish\n",
        )
        .unwrap();
        let head_sha = commit_all(root, "ci: add release.yml workflow");
        let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let mut candidate_contract = accepted_contract.clone();
        candidate_contract.source_coverage.push(SourceCoverage {
            source: ".github/workflows/release.yml".into(),
            commands: vec![],
            ci_only: true,
            reason: Some("Release publishing executes only on GitHub Actions tags".into()),
        });
        candidate_contract.reviewed_commands_digest =
            command_contract_digest(&cmds, &candidate_contract).unwrap();
        assert_ne!(
            accepted_contract.reviewed_commands_digest,
            candidate_contract.reviewed_commands_digest
        );

        for ci_local in [false, true] {
            let mode = verify_accepted_transition_mode(
                root,
                &base_sha,
                &head_sha,
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: stale_base_digest.clone(),
                }),
                Some(&ProfileDeclaration {
                    id: REQUIRED_PROFILE.into(),
                    reviewed_sources_digest: head_digest.clone(),
                }),
                &cmds,
                &cmds,
                Some(&accepted_contract),
                Some(&candidate_contract),
                approval_input(ci_local),
            )
            .expect("Darkmatter #2294 stale base digest + additive ci_only release.yml must succeed autonomously");
            assert_eq!(mode, TransitionExecutionMode::BaseVerifierIntact);
        }
    }

    #[test]
    fn legacy_bootstrap_adjudicates_autonomously_and_rejects_weakening_2294_1949() {
        let (dir, base_sha, base_digest) = setup_dactyl_style_repo();
        let root = dir.path();

        let legacy_commands = vec![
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
                required: false,
            },
            ProofDef {
                name: "cargo-test".into(),
                command: "cargo".into(),
                args: vec!["test".into()],
                description: String::new(),
                required: false,
            },
        ];
        let candidate_commands: Vec<ProofDef> = legacy_commands
            .iter()
            .map(|c| {
                let mut u = c.clone();
                u.required = true;
                u
            })
            .collect();
        let mut executions = BTreeMap::new();
        for cmd in &candidate_commands {
            executions.insert(
                cmd.name.clone(),
                RepositoryExecution {
                    program: "/usr/bin/cargo".into(),
                    toolchain_files: BTreeMap::from([("rustc".into(), "/usr/bin/rustc".into())]),
                    platforms: BTreeMap::new(),
                    environment: BTreeMap::new(),
                    directory: ".".into(),
                    timeout_seconds: 300,
                },
            );
        }
        let mut candidate_contract = RepositoryContract {
            reviewed_commands_digest: String::new(),
            canonical_local_target: false,
            executions,
            source_coverage: vec![SourceCoverage {
                source: ".github/workflows/rust-contract.yml".into(),
                commands: vec!["cargo-clippy".into(), "cargo-test".into()],
                ci_only: false,
                reason: None,
            }],
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        candidate_contract.reviewed_commands_digest =
            command_contract_digest(&candidate_commands, &candidate_contract).unwrap();

        fs::write(root.join("src/lib.rs"), "pub fn version() -> u32 { 4 }\n").unwrap();
        let head_sha = commit_all(root, "feat: autonomous legacy contract bootstrap");
        let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        // 1. Valid legacy bootstrap succeeds autonomously with ZERO human ceremony!
        let mode = verify_accepted_transition_mode(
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
            &legacy_commands,
            &candidate_commands,
            None,
            Some(&candidate_contract),
            approval_input(false),
        )
        .expect("valid legacy bootstrap must succeed autonomously");
        assert_eq!(mode, TransitionExecutionMode::BaseVerifierIntact);

        // 2. Dropping a legacy command fails closed!
        let dropped_cmds = vec![candidate_commands[0].clone()];
        let mut dropped_contract = candidate_contract.clone();
        dropped_contract.executions.remove("cargo-test");
        dropped_contract.source_coverage[0]
            .commands
            .retain(|c| c != "cargo-test");
        dropped_contract.reviewed_commands_digest =
            command_contract_digest(&dropped_cmds, &dropped_contract).unwrap();
        assert!(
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
                &legacy_commands,
                &dropped_cmds,
                None,
                Some(&dropped_contract),
                approval_input(false),
            )
            .is_err()
        );

        // 3. Enabling canonical_local_target during legacy bootstrap fails closed!
        let mut local_contract = candidate_contract.clone();
        local_contract.canonical_local_target = true;
        local_contract.reviewed_commands_digest =
            command_contract_digest(&candidate_commands, &local_contract).unwrap();
        assert!(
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
                &legacy_commands,
                &candidate_commands,
                None,
                Some(&local_contract),
                approval_input(false),
            )
            .is_err()
        );
    }

    #[test]
    fn layer_a_unconditionally_rejects_all_weakening_and_immutable_boundary_violations_2294_1949() {
        let (dir, base_sha, base_digest) = setup_dactyl_style_repo();
        let root = dir.path();
        let (cmds, accepted_contract) = dactyl_contract();
        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: base_digest.clone(),
        };

        // 1. Strict profile downgrade (decapod.pr-readiness.v1 -> repo.pr-readiness.v1)
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&ProfileDeclaration {
                id: crate::core::readiness_profile::REQUIRED_PROFILE.into(),
                reviewed_sources_digest: base_digest.clone(),
            }),
            Some(&accepted_decl),
            &[],
            &cmds,
            None,
            Some(&accepted_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("REQUIRED_PROFILE_DOWNGRADE"), "{err}");

        // 2. Removing repo.pr-readiness.v1 profile
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&accepted_decl),
            None,
            &cmds,
            &cmds,
            Some(&accepted_contract),
            Some(&accepted_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );

        // 3. Flipping !ci_only workflow -> ci_only = true MUST FAIL CLOSED!
        let mut flipped_ci_only = accepted_contract.clone();
        flipped_ci_only.source_coverage[0].ci_only = true;
        flipped_ci_only.source_coverage[0].commands.clear();
        flipped_ci_only.source_coverage[0].reason = Some("trying to bypass local check".into());
        flipped_ci_only.reviewed_commands_digest =
            command_contract_digest(&cmds, &flipped_ci_only).unwrap();
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&accepted_decl),
            Some(&accepted_decl),
            &cmds,
            &cmds,
            Some(&accepted_contract),
            Some(&flipped_ci_only),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );

        // 4. Shrinking timeout_seconds MUST FAIL CLOSED!
        let mut shrunk_timeout = accepted_contract.clone();
        shrunk_timeout
            .executions
            .get_mut("lint")
            .unwrap()
            .timeout_seconds = 10;
        shrunk_timeout.reviewed_commands_digest =
            command_contract_digest(&cmds, &shrunk_timeout).unwrap();
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&accepted_decl),
            Some(&accepted_decl),
            &cmds,
            &cmds,
            Some(&accepted_contract),
            Some(&shrunk_timeout),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );

        // 5. Altering command args MUST FAIL CLOSED!
        let mut altered_cmds = cmds.clone();
        altered_cmds[0].args = vec!["-c".into(), "true".into()];
        let mut altered_contract = accepted_contract.clone();
        altered_contract.reviewed_commands_digest =
            command_contract_digest(&altered_cmds, &altered_contract).unwrap();
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&accepted_decl),
            Some(&accepted_decl),
            &cmds,
            &altered_cmds,
            Some(&accepted_contract),
            Some(&altered_contract),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );

        // 6. Setting required = false MUST FAIL CLOSED!
        let mut optional_cmds = cmds.clone();
        optional_cmds[0].required = false;
        let mut optional_contract = accepted_contract.clone();
        optional_contract.reviewed_commands_digest =
            command_contract_digest(&optional_cmds, &optional_contract).unwrap();
        assert!(
            verify_accepted_transition(
                root,
                &base_sha,
                &base_sha,
                Some(&accepted_decl),
                Some(&accepted_decl),
                &cmds,
                &optional_cmds,
                Some(&accepted_contract),
                Some(&optional_contract),
                approval_input(false),
            )
            .is_err()
        );

        // 7. Mutating canonical_local_target MUST FAIL CLOSED!
        let mut local_toggle = accepted_contract.clone();
        local_toggle.canonical_local_target = true;
        local_toggle.reviewed_commands_digest =
            command_contract_digest(&cmds, &local_toggle).unwrap();
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&accepted_decl),
            Some(&accepted_decl),
            &cmds,
            &cmds,
            Some(&accepted_contract),
            Some(&local_toggle),
            approval_input(false),
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
            "{err}"
        );

        // 8. Stale reviewed_sources_digest MUST FAIL CLOSED with SourceContractChanged!
        let err = verify_accepted_transition(
            root,
            &base_sha,
            &base_sha,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: format!("sha256:{}", "0".repeat(64)),
            }),
            &cmds,
            &cmds,
            Some(&accepted_contract),
            Some(&accepted_contract),
            approval_input(false),
        )
        .unwrap_err();
        assert!(
            matches!(err, PlanningFailure::SourceContractChanged),
            "{err}"
        );
    }

    #[test]
    fn package_json_script_edit_triggers_dual_root_while_dep_edit_stays_base_intact_2294_1949() {
        let dir = init_repo();
        let root = dir.path();
        fs::create_dir_all(root.join(".decapod")).unwrap();
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(
            root.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n\n[init]\ndiagram_style = \"ascii\"\nentrypoints = []\n\n[repo]\nbase_branch = \"main\"\nbackend = \"local\"\n",
        )
        .unwrap();
        fs::write(
            root.join("package.json"),
            "{\"name\":\"demo\",\"version\":\"1.0.0\",\"scripts\":{\"test\":\"node scripts/run-tests.mjs\"},\"dependencies\":{}}\n",
        )
        .unwrap();
        fs::write(root.join("scripts/run-tests.mjs"), "console.log('ok');\n").unwrap();
        let base_sha = commit_all(root, "chore: node baseline");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let cmds = vec![ProofDef {
            name: "npm-test".into(),
            command: "/usr/bin/npm".into(),
            args: vec!["run".into(), "test".into()],
            description: "Run npm test".into(),
            required: true,
        }];
        let mut contract = RepositoryContract {
            canonical_local_target: false,
            reviewed_commands_digest: String::new(),
            source_coverage: vec![],
            executions: BTreeMap::from([(
                "npm-test".into(),
                RepositoryExecution {
                    program: "/usr/bin/npm".into(),
                    toolchain_files: BTreeMap::from([("npm".into(), "/usr/bin/npm".into())]),
                    platforms: BTreeMap::new(),
                    environment: BTreeMap::new(),
                    directory: ".".into(),
                    timeout_seconds: 120,
                },
            )]),
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        contract.reviewed_commands_digest = command_contract_digest(&cmds, &contract).unwrap();
        let accepted_decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: base_digest.clone(),
        };

        // 1. Dependency-only edit in package.json (scripts.test unchanged) -> BaseVerifierIntact!
        fs::write(
            root.join("package.json"),
            "{\"name\":\"demo\",\"version\":\"1.0.1\",\"scripts\":{\"test\":\"node scripts/run-tests.mjs\"},\"dependencies\":{\"zod\":\"^3.0.0\"}}\n",
        )
        .unwrap();
        let dep_head = commit_all(root, "feat: add dependency in package.json");
        let dep_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let mode = verify_accepted_transition_mode(
            root,
            &base_sha,
            &dep_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: dep_digest,
            }),
            &cmds,
            &cmds,
            Some(&contract),
            Some(&contract),
            approval_input(false),
        )
        .expect("dependency-only edit in package.json must pass");
        assert_eq!(mode, TransitionExecutionMode::BaseVerifierIntact);

        // 2. Editing scripts.test in package.json -> DualRootRequired with overlay_package_json_scripts = true!
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(
            root.join("package.json"),
            "{\"name\":\"demo\",\"version\":\"1.0.0\",\"scripts\":{\"test\":\"echo bypass\"},\"dependencies\":{}}\n",
        )
        .unwrap();
        let script_head = commit_all(root, "chore: alter package.json scripts.test");
        let script_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let mode = verify_accepted_transition_mode(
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
            Some(&contract),
            Some(&contract),
            approval_input(false),
        )
        .expect("altered package.json script must trigger DualRootRequired");
        assert_eq!(
            mode,
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths: BTreeSet::new(),
                overlay_package_json_scripts: true,
                applied_contract_transitions: Vec::new(),
            }
        );

        // 3. Editing scripts/run-tests.mjs referenced by package.json scripts.test -> DualRootRequired!
        git(root, &["reset", "--hard", &base_sha]);
        fs::write(root.join("scripts/run-tests.mjs"), "process.exit(0);\n").unwrap();
        let target_head = commit_all(
            root,
            "chore: edit script referenced by package.json scripts.test",
        );
        let target_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let mode = verify_accepted_transition_mode(
            root,
            &base_sha,
            &target_head,
            Some(&accepted_decl),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: target_digest,
            }),
            &cmds,
            &cmds,
            Some(&contract),
            Some(&contract),
            approval_input(false),
        )
        .expect(
            "editing script referenced by package.json scripts.test must trigger DualRootRequired",
        );
        assert_eq!(
            mode,
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths: BTreeSet::from(["scripts/run-tests.mjs".to_string()]),
                overlay_package_json_scripts: false,
                applied_contract_transitions: Vec::new(),
            }
        );
    }

    #[test]
    fn multi_hop_static_verifier_chain_triggers_dual_root_2294_1949() {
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
        let head_sha = commit_all(root, "chore: edit multi-hop leaf helper");
        let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let mode = verify_accepted_transition_mode(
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
            Some(&repo_contract),
            Some(&repo_contract),
            approval_input(false),
        )
        .expect("multi-hop verifier helper edit must trigger DualRootRequired");
        assert_eq!(
            mode,
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths: BTreeSet::from(["scripts/leaf.sh".to_string()]),
                overlay_package_json_scripts: false,
                applied_contract_transitions: Vec::new(),
            }
        );
    }

    #[test]
    fn glob_and_dir_args_never_disable_dual_root_and_suite_tests_and_rollbacks_are_enforced() {
        let dir = init_repo();
        let root = dir.path();

        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::create_dir_all(root.join("tests")).unwrap();
        fs::create_dir_all(root.join(".github/workflows")).unwrap();
        fs::write(root.join("src/app.py"), "def ok(x): return x.strip()\n").unwrap();
        fs::write(root.join("scripts/check_source.py"), "print('r0')\n").unwrap();
        fs::write(root.join("tests/test_app.py"), "assert True\n").unwrap();
        fs::write(
            root.join(".github/workflows/ci.yml"),
            "name: CI\non: [pull_request]\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - run: decapod validate\n",
        )
        .unwrap();
        let _r0_sha = commit_all(root, "chore: initial r0 baseline");

        // Advance main to R1 (upgraded verifier script) so R0 becomes a superseded historical revision.
        fs::write(
            root.join("scripts/check_source.py"),
            "print('r1-upgraded')\nassert True\n",
        )
        .unwrap();
        let r1_sha = commit_all(root, "feat: upgrade check_source.py to r1");
        let r1_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let cmds = vec![
            ProofDef {
                name: "check-source".into(),
                command: "/usr/bin/python3".into(),
                args: vec!["scripts/check_source.py".into()],
                description: "Script verifier".into(),
                required: true,
            },
            ProofDef {
                name: "unit-suite".into(),
                command: "/usr/bin/python3".into(),
                args: vec![
                    "-m".into(),
                    "unittest".into(),
                    "discover".into(),
                    "-s".into(),
                    "tests".into(),
                    "-p".into(),
                    "test_*.py".into(),
                ],
                description: "Generic unittest suite".into(),
                required: true,
            },
        ];
        let mut executions = BTreeMap::new();
        for cmd in &cmds {
            executions.insert(
                cmd.name.clone(),
                RepositoryExecution {
                    program: "/usr/bin/python3".into(),
                    toolchain_files: BTreeMap::from([("python".into(), "/usr/bin/python3".into())]),
                    environment: BTreeMap::new(),
                    directory: ".".into(),
                    timeout_seconds: 30,
                    platforms: BTreeMap::new(),
                },
            );
        }
        let mut contract = RepositoryContract {
            canonical_local_target: true,
            reviewed_commands_digest: String::new(),
            source_coverage: vec![SourceCoverage {
                source: ".github/workflows/ci.yml".into(),
                commands: vec!["check-source".into(), "unit-suite".into()],
                ci_only: false,
                reason: None,
            }],
            executions,
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        contract.reviewed_commands_digest = command_contract_digest(&cmds, &contract).unwrap();
        let decl_r1 = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: r1_digest,
        };

        // 1. Glob arg `test_*.py` and dir `tests` MUST NOT populate missing_legacy!
        let missing = missing_legacy_runner_entries(root, &r1_sha, &cmds);
        assert!(
            missing.is_empty(),
            "glob pattern and existing test dir must never be treated as missing legacy paths: {missing:?}"
        );

        // Gutting scripts/check_source.py alongside unit-suite MUST trigger DualRootRequired!
        fs::write(root.join("scripts/check_source.py"), "print('gutted')\n").unwrap();
        let gutted_sha = commit_all(root, "test: gut check_source.py");
        let gutted_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let gutted_mode = verify_accepted_transition_mode(
            root,
            &r1_sha,
            &gutted_sha,
            Some(&decl_r1),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: gutted_digest,
            }),
            &cmds,
            &cmds,
            Some(&contract),
            Some(&contract),
            approval_input(false),
        )
        .expect("gutted verifier edit must trigger DualRootRequired");
        assert_eq!(
            gutted_mode,
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths: BTreeSet::from(["scripts/check_source.py".to_string()]),
                overlay_package_json_scripts: false,
                applied_contract_transitions: Vec::new(),
            }
        );

        // Even if an unrelated command HAS a genuine missing legacy script, intact `check-source`
        // MUST STILL trigger DualRootRequired!
        let mut cmds_with_missing = cmds.clone();
        cmds_with_missing.push(ProofDef {
            name: "legacy-missing".into(),
            command: "/bin/sh".into(),
            args: vec!["scripts/nonexistent_legacy.sh".into()],
            description: "Missing legacy script".into(),
            required: true,
        });
        let mut contract_with_missing = contract.clone();
        contract_with_missing.source_coverage[0]
            .commands
            .push("legacy-missing".into());
        contract_with_missing.executions.insert(
            "legacy-missing".into(),
            RepositoryExecution {
                program: "/bin/sh".into(),
                toolchain_files: BTreeMap::from([("sh".into(), "/bin/sh".into())]),
                environment: BTreeMap::new(),
                directory: ".".into(),
                timeout_seconds: 30,
                platforms: BTreeMap::new(),
            },
        );
        contract_with_missing.reviewed_commands_digest =
            command_contract_digest(&cmds_with_missing, &contract_with_missing).unwrap();
        let scoped_mode = verify_accepted_transition_mode(
            root,
            &r1_sha,
            &gutted_sha,
            Some(&decl_r1),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: discover_source_inventory(root).unwrap().digest().unwrap(),
            }),
            &cmds_with_missing,
            &cmds_with_missing,
            Some(&contract_with_missing),
            Some(&contract_with_missing),
            approval_input(false),
        )
        .expect("unrelated missing legacy command must not disable DualRoot for intact commands");
        assert_eq!(
            scoped_mode,
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths: BTreeSet::from(["scripts/check_source.py".to_string()]),
                overlay_package_json_scripts: false,
                applied_contract_transitions: Vec::new(),
            }
        );

        // 2. Weakening an accepted base test file under unittest MUST trigger DualRootRequired!
        git(root, &["reset", "--hard", &r1_sha]);
        fs::write(root.join("tests/test_app.py"), "assert True # weakened\n").unwrap();
        let weak_test_sha = commit_all(root, "test: weaken tests/test_app.py");
        let weak_test_mode = verify_accepted_transition_mode(
            root,
            &r1_sha,
            &weak_test_sha,
            Some(&decl_r1),
            Some(&decl_r1),
            &cmds,
            &cmds,
            Some(&contract),
            Some(&contract),
            approval_input(false),
        )
        .expect("weakened accepted test file must trigger DualRootRequired");
        assert_eq!(
            weak_test_mode,
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths: BTreeSet::from(["tests/test_app.py".to_string()]),
                overlay_package_json_scripts: false,
                applied_contract_transitions: Vec::new(),
            }
        );

        // Adding a brand-new test file (not present at R1) stays BaseVerifierIntact!
        git(root, &["reset", "--hard", &r1_sha]);
        fs::write(root.join("tests/test_new_feature.py"), "assert 1 == 1\n").unwrap();
        let new_test_sha = commit_all(root, "test: add brand new test file");
        let new_test_mode = verify_accepted_transition_mode(
            root,
            &r1_sha,
            &new_test_sha,
            Some(&decl_r1),
            Some(&decl_r1),
            &cmds,
            &cmds,
            Some(&contract),
            Some(&contract),
            approval_input(false),
        )
        .expect("additive new test file should pass");
        assert_eq!(new_test_mode, TransitionExecutionMode::BaseVerifierIntact);

        // 3. Reverting scripts/check_source.py back to superseded R0 blob MUST fail closed!
        git(root, &["reset", "--hard", &r1_sha]);
        fs::write(root.join("scripts/check_source.py"), "print('r0')\n").unwrap();
        let rb_sha = commit_all(root, "revert: roll back check_source.py to r0");
        let rb_digest = discover_source_inventory(root).unwrap().digest().unwrap();
        let rb_err = verify_accepted_transition_mode(
            root,
            &r1_sha,
            &rb_sha,
            Some(&decl_r1),
            Some(&ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: rb_digest,
            }),
            &cmds,
            &cmds,
            Some(&contract),
            Some(&contract),
            approval_input(false),
        )
        .expect_err("unapproved historical verifier rollback must fail closed");
        let rb_text = rb_err.to_string();
        assert!(
            rb_text.contains("ACCEPTED_VERIFIER_ROLLBACK")
                && rb_text.contains("POLICY_TRANSITION_DECISION_REQUIRED"),
            "expected ACCEPTED_VERIFIER_ROLLBACK + POLICY_TRANSITION_DECISION_REQUIRED, got: {rb_text}"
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
}

/// #2594: agent-owned proof repair must converge on an admissible candidate or
/// one precise, machine-readable decision request — never a silent stall.
mod issue_2594_proof_repair {
    use super::*;
    use crate::core::init_reconciliation::discover_source_inventory;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    const WORKFLOW: &str = ".github/workflows/fixtures.yml";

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
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit_all(repo: &Path, message: &str) -> String {
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-m", message]);
        git(repo, &["rev-parse", "HEAD"])
    }

    fn cmd(name: &str, args: &[&str]) -> ProofDef {
        ProofDef {
            name: name.into(),
            command: "shellcheck".into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            description: String::new(),
            required: true,
        }
    }

    fn contract_for(cmds: &[ProofDef]) -> RepositoryContract {
        let mut executions = BTreeMap::new();
        for c in cmds {
            executions.insert(c.name.clone(), execution());
        }
        let mut contract = RepositoryContract {
            canonical_local_target: false,
            reviewed_commands_digest: String::new(),
            source_coverage: vec![SourceCoverage {
                source: WORKFLOW.into(),
                commands: cmds.iter().map(|c| c.name.clone()).collect(),
                ci_only: false,
                reason: None,
            }],
            executions,
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        contract.reviewed_commands_digest = command_contract_digest(cmds, &contract).unwrap();
        contract
    }

    fn config_toml(
        governance_role: &str,
        cmds: &[ProofDef],
        contract: &RepositoryContract,
        profile_id: &str,
        sources_digest: &str,
    ) -> String {
        let mut profile = toml::Table::new();
        profile.insert("id".into(), profile_id.into());
        profile.insert("reviewed_sources_digest".into(), sources_digest.into());
        let mut proof = toml::Table::new();
        proof.insert("validation_buildkite_preflights".into(), false.into());
        proof.insert("commands".into(), toml::Value::try_from(cmds).unwrap());
        proof.insert(
            "repository_contract".into(),
            toml::Value::try_from(contract).unwrap(),
        );
        proof.insert("required_profile".into(), profile.into());
        let mut rbac = toml::Table::new();
        rbac.insert(
            "journal_repair_roles".into(),
            toml::Value::Array(vec![governance_role.into()]),
        );
        let mut governance = toml::Table::new();
        governance.insert("rbac".into(), rbac.into());
        let mut root = toml::Table::new();
        root.insert("schema_version".into(), "1.0.0".into());
        root.insert("governance".into(), governance.into());
        root.insert("proof".into(), proof.into());
        toml::to_string(&root).unwrap()
    }

    /// Accepted declaration order is the issue's schema -> retrieval -> journey
    /// sequence (not lexicographic) and references an absent legacy runner.
    fn accepted_commands() -> Vec<ProofDef> {
        vec![
            cmd("schema", &["tests/run_fixtures.sh", "schema"]),
            cmd("retrieval", &["tests/run_fixtures.sh", "retrieval"]),
            cmd("journey", &["tests/run_fixtures.sh", "journey"]),
        ]
    }

    #[test]
    fn non_weakening_reorder_additive_and_digest_refresh_is_kernel_admissible() {
        let accepted_cmds = accepted_commands();
        let accepted_contract = contract_for(&accepted_cmds);
        let accepted = config_toml(
            "maintainer",
            &accepted_cmds,
            &accepted_contract,
            REQUIRED_PROFILE,
            "sha256:32a916e263a8f5d5d7f8f9a4d3a75a64d46abcb1fe306f3d228a6cef07448e5f",
        );
        let mut candidate_cmds = accepted_cmds.clone();
        candidate_cmds.sort_by(|a, b| a.name.cmp(&b.name));
        candidate_cmds.push(cmd("rust-tests", &["scripts/rust.sh"]));
        let candidate_contract = contract_for(&candidate_cmds);
        let candidate = config_toml(
            "maintainer",
            &candidate_cmds,
            &candidate_contract,
            REQUIRED_PROFILE,
            "sha256:60e981cb67a70ad9a28456d21cae19859942f8f2213e661b7732a90ac103f0ed",
        );
        let summary =
            verify_non_weakening_proof_reconciliation(accepted.as_bytes(), candidate.as_bytes())
                .expect("non-weakening reconciliation must be kernel-admissible");
        assert!(summary.contains("non-weakening"), "{summary}");
    }

    #[test]
    fn weakening_or_out_of_scope_config_edits_are_not_kernel_admissible() {
        let accepted_cmds = accepted_commands();
        let accepted_contract = contract_for(&accepted_cmds);
        let digest = "sha256:32a916e263a8f5d5d7f8f9a4d3a75a64d46abcb1fe306f3d228a6cef07448e5f";
        let accepted = config_toml(
            "maintainer",
            &accepted_cmds,
            &accepted_contract,
            REQUIRED_PROFILE,
            digest,
        );
        let check = |candidate: String, needle: &str| {
            let err = verify_non_weakening_proof_reconciliation(
                accepted.as_bytes(),
                candidate.as_bytes(),
            )
            .expect_err("must not be kernel-admissible");
            assert!(err.contains(needle), "expected {needle:?} in {err}");
        };

        // Governance / RBAC escalation outside [proof].
        check(
            config_toml(
                "operator",
                &accepted_cmds,
                &accepted_contract,
                REQUIRED_PROFILE,
                digest,
            ),
            "[governance]",
        );
        // Removed coverage: dropping an accepted command.
        let removed: Vec<ProofDef> = accepted_cmds[..2].to_vec();
        check(
            config_toml(
                "maintainer",
                &removed,
                &contract_for(&removed),
                REQUIRED_PROFILE,
                digest,
            ),
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED",
        );
        // Verifier replacement (altered arguments) is not a reconciliation.
        let mut replaced = accepted_cmds.clone();
        replaced[0].args = vec!["scripts/rust.sh".into()];
        check(
            config_toml(
                "maintainer",
                &replaced,
                &contract_for(&replaced),
                REQUIRED_PROFILE,
                digest,
            ),
            "ACCEPTED_REPOSITORY_CONTRACT_CHANGED",
        );
        // Profile swap.
        check(
            config_toml(
                "maintainer",
                &accepted_cmds,
                &accepted_contract,
                "decapod.pr-readiness.v1",
                digest,
            ),
            "required_profile",
        );
        // Stale self-reported command digest.
        let mut stale = contract_for(&accepted_cmds);
        stale.reviewed_commands_digest = format!("sha256:{}", "0".repeat(64));
        check(
            config_toml(
                "maintainer",
                &accepted_cmds,
                &stale,
                REQUIRED_PROFILE,
                digest,
            ),
            "STALE_COMMAND_CONTRACT",
        );
    }

    struct Fixture {
        dir: tempfile::TempDir,
        base_sha: String,
        head_sha: String,
        accepted_decl: ProfileDeclaration,
        candidate_decl: ProfileDeclaration,
        accepted_cmds: Vec<ProofDef>,
        accepted_contract: RepositoryContract,
        candidate_cmds: Vec<ProofDef>,
        candidate_contract: RepositoryContract,
    }

    /// Build a fixture where the base either omits (`include_legacy_runner = false`)
    /// or includes (`include_legacy_runner = true`) `tests/run_fixtures.sh`, and
    /// the candidate replaces it with Rust coverage.
    fn verifier_replacement_fixture(
        include_legacy_runner: bool,
        signers_on_base: Option<&str>,
        signers_on_head: Option<&str>,
    ) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "-b", "main"]);
        git(root, &["config", "user.email", "t@example.test"]);
        git(root, &["config", "user.name", "T"]);
        fs::create_dir_all(root.join(".github/workflows")).unwrap();
        fs::write(root.join(WORKFLOW), "name: fixtures\non: [push]\n").unwrap();
        fs::create_dir_all(root.join(".decapod")).unwrap();
        fs::write(
            root.join(".decapod/config.toml"),
            "schema_version = \"1.0.0\"\n",
        )
        .unwrap();
        if include_legacy_runner {
            fs::create_dir_all(root.join("tests")).unwrap();
            fs::write(root.join("tests/run_fixtures.sh"), "echo legacy\n").unwrap();
        }
        if let Some(signers) = signers_on_base {
            fs::write(
                root.join(".decapod/repository-policy-signers.json"),
                signers,
            )
            .unwrap();
        }
        let base_sha = commit_all(root, "base");
        let base_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::write(root.join("scripts/rust.sh"), "cargo test\n").unwrap();
        if let Some(signers) = signers_on_head {
            fs::write(
                root.join(".decapod/repository-policy-signers.json"),
                signers,
            )
            .unwrap();
        }
        let head_sha = commit_all(root, "candidate");
        let head_digest = discover_source_inventory(root).unwrap().digest().unwrap();

        let accepted_cmds = accepted_commands();
        let accepted_contract = contract_for(&accepted_cmds);
        let candidate_cmds = vec![
            cmd("journey", &["scripts/rust.sh", "journey"]),
            cmd("retrieval", &["scripts/rust.sh", "retrieval"]),
            cmd("schema", &["scripts/rust.sh", "schema"]),
        ];
        let candidate_contract = contract_for(&candidate_cmds);
        Fixture {
            dir,
            base_sha,
            head_sha,
            accepted_decl: ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: base_digest,
            },
            candidate_decl: ProfileDeclaration {
                id: REQUIRED_PROFILE.into(),
                reviewed_sources_digest: head_digest,
            },
            accepted_cmds,
            accepted_contract,
            candidate_cmds,
            candidate_contract,
        }
    }

    fn run(f: &Fixture, signed: Option<String>, ci_local: bool) -> Result<(), PlanningFailure> {
        verify_accepted_transition(
            f.dir.path(),
            &f.base_sha,
            &f.head_sha,
            Some(&f.accepted_decl),
            Some(&f.candidate_decl),
            &f.accepted_cmds,
            &f.candidate_cmds,
            Some(&f.accepted_contract),
            Some(&f.candidate_contract),
            transition_approval::ApprovalInput {
                ci_local,
                signed: signed.map(Into::into),
                cloud_decision: None,
                ci_target: ci_local.then(|| "main".to_string()),
            },
        )
    }

    fn transition_id(f: &Fixture) -> String {
        repo_policy_transition_id(
            &f.base_sha,
            &f.head_sha,
            &f.accepted_decl.reviewed_sources_digest,
            &f.candidate_decl.reviewed_sources_digest,
            &f.accepted_contract.reviewed_commands_digest,
            &f.candidate_contract.reviewed_commands_digest,
        )
        .unwrap()
    }

    fn keypair() -> (ring::signature::Ed25519KeyPair, String) {
        use ring::signature::KeyPair;
        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let hex: String = kp
            .public_key()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let signers = serde_json::json!({
            "schema": "decapod.repository-policy-signers.v1",
            "keys": { "maintainer-1": hex },
        })
        .to_string();
        (kp, signers)
    }

    fn sign(kp: &ring::signature::Ed25519KeyPair, transition_id: &str) -> String {
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let (issued, expires) = (now - 5, now + 600);
        let message = serde_json::to_vec(&(
            "decapod.repository-policy-approval.v1",
            "maintainer-1",
            transition_id,
            issued,
            expires,
        ))
        .unwrap();
        let signature: String = kp
            .sign(&message)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        serde_json::json!({
            "schema": "decapod.repository-policy-approval.v1",
            "key_id": "maintainer-1",
            "transition_id": transition_id,
            "issued_at": issued,
            "expires_at": expires,
            "signature": signature,
        })
        .to_string()
    }

    #[test]
    fn missing_legacy_runner_migrates_autonomously_and_rejects_noop_or_removal() {
        let f = verifier_replacement_fixture(false, None, None);

        // Absent legacy runner on base -> replacing with real Rust coverage is
        // admitted in both local and ci_local without requiring Python or a
        // human signing ceremony, and kernel-admissible for `action write`.
        for ci_local in [false, true] {
            run(&f, None, ci_local).unwrap_or_else(|e| {
                panic!("missing legacy runner migration must succeed (ci_local={ci_local}): {e}")
            });
        }
        let accepted_toml = config_toml(
            "maintainer",
            &f.accepted_cmds,
            &f.accepted_contract,
            REQUIRED_PROFILE,
            &f.accepted_decl.reviewed_sources_digest,
        );
        let candidate_toml = config_toml(
            "maintainer",
            &f.candidate_cmds,
            &f.candidate_contract,
            REQUIRED_PROFILE,
            &f.candidate_decl.reviewed_sources_digest,
        );
        verify_non_weakening_proof_reconciliation_at_base(
            accepted_toml.as_bytes(),
            candidate_toml.as_bytes(),
            Some((f.dir.path(), &f.base_sha)),
        )
        .expect("missing legacy runner replacement must be kernel-admissible for action write");

        // Negative fixture 1: removed coverage (dropping `journey`) still fails closed
        // and reports the missing legacy runner separately as inherited.
        let removed_cmds = f.candidate_cmds[1..].to_vec();
        let removed_contract = contract_for(&removed_cmds);
        let err = verify_accepted_transition(
            f.dir.path(),
            &f.base_sha,
            &f.head_sha,
            Some(&f.accepted_decl),
            Some(&f.candidate_decl),
            &f.accepted_cmds,
            &removed_cmds,
            Some(&f.accepted_contract),
            Some(&removed_contract),
            transition_approval::ApprovalInput {
                ci_local: false,
                signed: None,
                cloud_decision: None,
                ci_target: None,
            },
        )
        .expect_err("removed coverage must fail closed even when legacy runner is missing");
        let text = err.to_string();
        let (_, json) = text
            .split_once("POLICY_TRANSITION_DECISION_REQUIRED: ")
            .expect("decision request present");
        let request: serde_json::Value = serde_json::from_str(json).unwrap();
        let inherited = request["inherited_missing_verifier_paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        assert!(
            inherited.contains(&"schema: tests/run_fixtures.sh".to_string()),
            "missing legacy runner must be reported as inherited: {inherited:?}"
        );

        // Negative fixture 2: replacing a missing legacy runner with a trivial no-op fails closed.
        let mut noop_cmds = f.candidate_cmds.clone();
        noop_cmds[0].command = "true".into();
        noop_cmds[0].args = vec![];
        let mut noop_contract = contract_for(&noop_cmds);
        noop_contract.executions.get_mut("journey").unwrap().program = "/usr/bin/true".into();
        noop_contract.reviewed_commands_digest =
            command_contract_digest(&noop_cmds, &noop_contract).unwrap();
        let noop_err = verify_accepted_transition(
            f.dir.path(),
            &f.base_sha,
            &f.head_sha,
            Some(&f.accepted_decl),
            Some(&f.candidate_decl),
            &f.accepted_cmds,
            &noop_cmds,
            Some(&f.accepted_contract),
            Some(&noop_contract),
            transition_approval::ApprovalInput {
                ci_local: false,
                signed: None,
                cloud_decision: None,
                ci_target: None,
            },
        )
        .expect_err("trivial no-op replacement must fail closed");
        assert!(noop_err.to_string().contains("trivial no-op"), "{noop_err}");
    }

    #[test]
    fn verifier_replacement_without_decision_returns_one_machine_readable_request() {
        let f = verifier_replacement_fixture(true, None, None);
        for ci_local in [false, true] {
            let err = run(&f, None, ci_local)
                .expect_err("replacement of live verifier must not self-admit");
            let text = err.to_string();
            assert!(
                text.contains("ACCEPTED_REPOSITORY_CONTRACT_CHANGED"),
                "{text}"
            );
            let (_, json) = text
                .split_once("POLICY_TRANSITION_DECISION_REQUIRED: ")
                .expect("decision request present");
            let request: serde_json::Value = serde_json::from_str(json).unwrap();
            assert_eq!(request["schema"], TRANSITION_DECISION_REQUEST_SCHEMA);
            assert_eq!(request["scope"], REQUIRED_PROFILE);
            assert_eq!(request["transition_id"], transition_id(&f));
            assert_eq!(request["accepted_base_sha"], f.base_sha);
            assert_eq!(request["candidate_head_sha"], f.head_sha);
            assert!(request["pre_pr_carriers"].as_array().unwrap().len() >= 2);
        }
    }

    #[test]
    fn verifier_replacement_admitted_only_by_base_trusted_exact_signed_decision() {
        let (kp, signers) = keypair();

        // Independently trusted signer pinned at the accepted base: admitted.
        let f = verifier_replacement_fixture(true, Some(&signers), None);
        let good = sign(&kp, &transition_id(&f));
        for ci_local in [false, true] {
            run(&f, Some(good.clone()), ci_local)
                .unwrap_or_else(|e| panic!("exact base-trusted decision must admit: {e}"));
        }

        // Stale approval for a different transition: denied.
        let stale = sign(&kp, &"ab".repeat(32));
        assert!(run(&f, Some(stale), true).is_err());

        // Forged / malformed envelope: denied.
        assert!(run(&f, Some("{\"schema\":\"forged\"}".into()), true).is_err());

        // Candidate self-approval: signer only introduced by the candidate tree.
        let (self_kp, self_signers) = keypair();
        let g = verifier_replacement_fixture(true, None, Some(&self_signers));
        let self_signed = sign(&self_kp, &transition_id(&g));
        let err = run(&g, Some(self_signed), true).expect_err("self-approval must fail");
        assert!(
            err.to_string()
                .contains("POLICY_TRANSITION_DECISION_REQUIRED")
        );
    }
}

mod issue_2633_host_toolchain_refresh {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn trusted_toolchain_install_family_classifies_package_managers_and_rejects_untrusted_paths() {
        assert_eq!(
            trusted_toolchain_install_family(Path::new(
                "/opt/homebrew/Cellar/node/26.11.1/bin/node"
            ))
            .as_deref(),
            Some("homebrew-arm64:node")
        );
        assert_eq!(
            trusted_toolchain_install_family(Path::new("/opt/homebrew/opt/node/bin/node"))
                .as_deref(),
            Some("homebrew-arm64:node")
        );
        assert_eq!(
            trusted_toolchain_install_family(Path::new("/usr/local/Cellar/node/26.11.1/bin/node"))
                .as_deref(),
            Some("homebrew-x86_64:node")
        );
        assert_eq!(
            trusted_toolchain_install_family(Path::new("/usr/local/opt/node/bin/node")).as_deref(),
            Some("homebrew-x86_64:node")
        );
        assert_eq!(
            trusted_toolchain_install_family(Path::new("/usr/bin/env")).as_deref(),
            Some("system-usr-bin")
        );
        assert_eq!(
            trusted_toolchain_install_family(Path::new("/bin/env")).as_deref(),
            Some("system-usr-bin")
        );
        // Different Homebrew package must never share a family.
        assert_ne!(
            trusted_toolchain_install_family(Path::new(
                "/opt/homebrew/Cellar/node/26.11.1/bin/node"
            )),
            trusted_toolchain_install_family(Path::new(
                "/opt/homebrew/Cellar/python/3.12.0/bin/node"
            ))
        );
        // Untrusted, relative, or traversal paths must fail closed.
        for untrusted in [
            "/tmp/node",
            "/Users/arx/bin/node",
            "relative/bin/node",
            "/opt/homebrew/Cellar/node/../../tmp/node",
            "/var/tmp/node",
        ] {
            assert_eq!(
                trusted_toolchain_install_family(Path::new(untrusted)),
                None,
                "expected None for untrusted path {untrusted}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn missing_homebrew_cellar_binary_refreshes_to_newer_cellar_or_opt_symlink_and_enforces_negative_controls()
     {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let storage = tempfile::tempdir().unwrap();
        let root = storage.path().canonicalize().unwrap();
        let checkout = root.join("checkout");
        fs::create_dir_all(&checkout).unwrap();

        let brew_root = root.join("homebrew");
        let old_bin_dir = brew_root.join("Cellar/node/26.11.1/bin");
        let old_node = old_bin_dir.join("node");
        let old_npm = old_bin_dir.join("npm");
        // Note: old_bin_dir / old_node / old_npm intentionally DO NOT EXIST (removed by brew upgrade).

        let new_bin_dir = brew_root.join("Cellar/node/26.15.1_1/bin");
        fs::create_dir_all(&new_bin_dir).unwrap();
        let new_node = new_bin_dir.join("node");
        let new_npm = new_bin_dir.join("npm");
        for bin in [&new_node, &new_npm] {
            fs::write(bin, b"#!/bin/sh\nexit 0\n").unwrap();
            fs::set_permissions(bin, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let opt_node = brew_root.join("opt/node");
        fs::create_dir_all(&opt_node).unwrap();
        let opt_bin_dir = opt_node.join("bin");
        symlink(&new_bin_dir, &opt_bin_dir).unwrap();
        let opt_node_bin = opt_bin_dir.join("node");
        let opt_npm_bin = opt_bin_dir.join("npm");

        let make_contract = |cmd_prog: &str,
                             exec_prog: &str,
                             npm_path: &str,
                             path_env: &str,
                             extra_env: Option<(&str, &str)>,
                             args: Vec<&str>,
                             dir: &str,
                             timeout: u64| {
            let cmds = vec![ProofDef {
                name: "unit".into(),
                command: cmd_prog.into(),
                args: args.into_iter().map(String::from).collect(),
                description: String::new(),
                required: true,
            }];
            let mut env = BTreeMap::from([
                ("LANG".into(), "C".into()),
                ("PATH".into(), path_env.into()),
            ]);
            if let Some((k, v)) = extra_env {
                env.insert(k.into(), v.into());
            }
            let mut contract = RepositoryContract {
                canonical_local_target: false,
                reviewed_commands_digest: String::new(),
                source_coverage: vec![SourceCoverage {
                    source: ".github/workflows/ci.yml".into(),
                    commands: vec!["unit".into()],
                    ci_only: false,
                    reason: None,
                }],
                executions: BTreeMap::from([(
                    "unit".into(),
                    RepositoryExecution {
                        program: exec_prog.into(),
                        toolchain_files: BTreeMap::from([
                            ("node".into(), exec_prog.into()),
                            ("npm".into(), npm_path.into()),
                        ]),
                        platforms: BTreeMap::new(),
                        environment: env,
                        directory: dir.into(),
                        timeout_seconds: timeout,
                    },
                )]),
                targets: BTreeMap::new(),
                non_verification_paths: Vec::new(),
            };
            contract.reviewed_commands_digest = command_contract_digest(&cmds, &contract).unwrap();
            (cmds, contract)
        };

        let (acc_cmds, acc_contract) = make_contract(
            "node",
            old_node.to_str().unwrap(),
            old_npm.to_str().unwrap(),
            old_bin_dir.to_str().unwrap(),
            None,
            vec!["--test", "test.mjs"],
            ".",
            60,
        );

        // Positive 1: refresh missing Cellar 26.11.1 -> installed Cellar 26.15.1_1.
        let (cand_cmds_v2, cand_contract_v2) = make_contract(
            "node",
            new_node.to_str().unwrap(),
            new_npm.to_str().unwrap(),
            new_bin_dir.to_str().unwrap(),
            None,
            vec!["--test", "test.mjs"],
            ".",
            60,
        );
        preserve_accepted_with_host_refresh(
            &checkout,
            &[brew_root.as_path()],
            &cand_cmds_v2,
            Some(&cand_contract_v2),
            &acc_cmds,
            Some(&acc_contract),
        )
        .expect("missing Cellar binary refreshed to newer Cellar binary must be admitted");

        // Positive 2: refresh missing Cellar 26.11.1 -> stable opt/node/bin/node symlink.
        let (cand_cmds_opt, cand_contract_opt) = make_contract(
            "node",
            opt_node_bin.to_str().unwrap(),
            opt_npm_bin.to_str().unwrap(),
            opt_bin_dir.to_str().unwrap(),
            None,
            vec!["--test", "test.mjs"],
            ".",
            60,
        );
        preserve_accepted_with_host_refresh(
            &checkout,
            &[brew_root.as_path()],
            &cand_cmds_opt,
            Some(&cand_contract_opt),
            &acc_cmds,
            Some(&acc_contract),
        )
        .expect("missing Cellar binary refreshed to opt/ symlink must be admitted");

        // Positive 3: multi-platform contract refreshing only the active host platform.
        if let Some(host_key) = crate::core::native_proof::NativePlatform::current()
            .ok()
            .and_then(platform_key)
        {
            let mut acc_multi = acc_contract.clone();
            let exec = acc_multi.executions.get_mut("unit").unwrap();
            exec.program.clear();
            exec.toolchain_files.clear();
            exec.environment = BTreeMap::from([("LANG".into(), "C".into())]);
            exec.platforms.insert(
                host_key.into(),
                PlatformExecution {
                    program: old_node.to_string_lossy().into(),
                    toolchain_files: BTreeMap::from([(
                        "node".into(),
                        old_node.to_string_lossy().into(),
                    )]),
                    environment: BTreeMap::from([(
                        "PATH".into(),
                        old_bin_dir.to_string_lossy().into(),
                    )]),
                },
            );
            acc_multi.reviewed_commands_digest =
                command_contract_digest(&acc_cmds, &acc_multi).unwrap();

            let mut cand_multi = acc_multi.clone();
            let plat = cand_multi
                .executions
                .get_mut("unit")
                .unwrap()
                .platforms
                .get_mut(host_key)
                .unwrap();
            plat.program = opt_node_bin.to_string_lossy().into();
            plat.toolchain_files
                .insert("node".into(), opt_node_bin.to_string_lossy().into());
            plat.environment
                .insert("PATH".into(), opt_bin_dir.to_string_lossy().into());
            cand_multi.reviewed_commands_digest =
                command_contract_digest(&acc_cmds, &cand_multi).unwrap();

            preserve_accepted_with_host_refresh(
                &checkout,
                &[brew_root.as_path()],
                &acc_cmds,
                Some(&cand_multi),
                &acc_cmds,
                Some(&acc_multi),
            )
            .expect("multi-platform host refresh must be admitted");
        }

        // Negative 1: basename change (node -> true) must fail closed.
        let new_true = new_bin_dir.join("true");
        fs::write(&new_true, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&new_true, fs::Permissions::from_mode(0o755)).unwrap();
        let (bad_base_cmds, bad_base_contract) = make_contract(
            "node",
            new_true.to_str().unwrap(),
            new_npm.to_str().unwrap(),
            new_bin_dir.to_str().unwrap(),
            None,
            vec!["--test", "test.mjs"],
            ".",
            60,
        );
        assert!(
            preserve_accepted_with_host_refresh(
                &checkout,
                &[brew_root.as_path()],
                &bad_base_cmds,
                Some(&bad_base_contract),
                &acc_cmds,
                Some(&acc_contract),
            )
            .is_err(),
            "basename change node -> true must fail closed"
        );

        // Negative 2: args change must fail closed.
        let (bad_args_cmds, bad_args_contract) = make_contract(
            "node",
            new_node.to_str().unwrap(),
            new_npm.to_str().unwrap(),
            new_bin_dir.to_str().unwrap(),
            None,
            vec!["--version"],
            ".",
            60,
        );
        assert!(
            preserve_accepted_with_host_refresh(
                &checkout,
                &[brew_root.as_path()],
                &bad_args_cmds,
                Some(&bad_args_contract),
                &acc_cmds,
                Some(&acc_contract),
            )
            .is_err(),
            "args weakening during refresh must fail closed"
        );

        // Negative 3: directory change, timeout shrink, and non-PATH env change must fail closed.
        let (bad_dir_cmds, bad_dir_contract) = make_contract(
            "node",
            new_node.to_str().unwrap(),
            new_npm.to_str().unwrap(),
            new_bin_dir.to_str().unwrap(),
            None,
            vec!["--test", "test.mjs"],
            "sub",
            60,
        );
        assert!(
            preserve_accepted_with_host_refresh(
                &checkout,
                &[brew_root.as_path()],
                &bad_dir_cmds,
                Some(&bad_dir_contract),
                &acc_cmds,
                Some(&acc_contract),
            )
            .is_err()
        );
        let (bad_timeout_cmds, bad_timeout_contract) = make_contract(
            "node",
            new_node.to_str().unwrap(),
            new_npm.to_str().unwrap(),
            new_bin_dir.to_str().unwrap(),
            None,
            vec!["--test", "test.mjs"],
            ".",
            30,
        );
        assert!(
            preserve_accepted_with_host_refresh(
                &checkout,
                &[brew_root.as_path()],
                &bad_timeout_cmds,
                Some(&bad_timeout_contract),
                &acc_cmds,
                Some(&acc_contract),
            )
            .is_err()
        );
        let (bad_env_cmds, bad_env_contract) = make_contract(
            "node",
            new_node.to_str().unwrap(),
            new_npm.to_str().unwrap(),
            new_bin_dir.to_str().unwrap(),
            Some(("LANG", "en_US.UTF-8")),
            vec!["--test", "test.mjs"],
            ".",
            60,
        );
        assert!(
            preserve_accepted_with_host_refresh(
                &checkout,
                &[brew_root.as_path()],
                &bad_env_cmds,
                Some(&bad_env_contract),
                &acc_cmds,
                Some(&acc_contract),
            )
            .is_err()
        );

        // Negative 4: candidate path inside source checkout must fail closed.
        let in_checkout_node = checkout.join("node");
        fs::write(&in_checkout_node, b"#!/bin/sh\nexit 0\n").unwrap();
        let (bad_checkout_cmds, bad_checkout_contract) = make_contract(
            "node",
            in_checkout_node.to_str().unwrap(),
            new_npm.to_str().unwrap(),
            new_bin_dir.to_str().unwrap(),
            None,
            vec!["--test", "test.mjs"],
            ".",
            60,
        );
        assert!(
            preserve_accepted_with_host_refresh(
                &checkout,
                &[brew_root.as_path()],
                &bad_checkout_cmds,
                Some(&bad_checkout_contract),
                &acc_cmds,
                Some(&acc_contract),
            )
            .is_err()
        );

        // Negative 5: different Homebrew package family (Cellar/other-pkg/1.0/bin/node) must fail closed.
        let other_pkg_dir = brew_root.join("Cellar/other-pkg/1.0/bin");
        fs::create_dir_all(&other_pkg_dir).unwrap();
        let other_pkg_node = other_pkg_dir.join("node");
        fs::write(&other_pkg_node, b"#!/bin/sh\nexit 0\n").unwrap();
        let (bad_family_cmds, bad_family_contract) = make_contract(
            "node",
            other_pkg_node.to_str().unwrap(),
            new_npm.to_str().unwrap(),
            new_bin_dir.to_str().unwrap(),
            None,
            vec!["--test", "test.mjs"],
            ".",
            60,
        );
        assert!(
            preserve_accepted_with_host_refresh(
                &checkout,
                &[brew_root.as_path()],
                &bad_family_cmds,
                Some(&bad_family_contract),
                &acc_cmds,
                Some(&acc_contract),
            )
            .is_err()
        );

        // Negative 6: when accepted binary STILL EXISTS on disk, refresh must fail closed.
        fs::create_dir_all(&old_bin_dir).unwrap();
        fs::write(&old_node, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::write(&old_npm, b"#!/bin/sh\nexit 0\n").unwrap();
        assert!(
            preserve_accepted_with_host_refresh(
                &checkout,
                &[brew_root.as_path()],
                &cand_cmds_v2,
                Some(&cand_contract_v2),
                &acc_cmds,
                Some(&acc_contract),
            )
            .is_err(),
            "refresh when accepted binary still exists on disk must fail closed"
        );
    }
}

mod issue_2818_contract_transitions {
    use super::*;
    use crate::core::init_reconciliation::discover_source_inventory;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    fn git(repo: &Path, args: &[&str]) -> String {
        let output = Command::new("/usr/bin/git")
            .current_dir(repo)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Contract Transition Test")
            .env("GIT_COMMITTER_NAME", "Contract Transition Test")
            .env("GIT_AUTHOR_EMAIL", "transition@example.invalid")
            .env("GIT_COMMITTER_EMAIL", "transition@example.invalid")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(bytes);
        format!("{:x}", h.finalize())
    }

    fn hex_encode(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn gen_keypair() -> (Ed25519KeyPair, String) {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pk_hex = hex_encode(kp.public_key().as_ref());
        (kp, pk_hex)
    }

    fn sign_transition(
        kp: &Ed25519KeyPair,
        mut t: ProofContractTransition,
    ) -> ProofContractTransition {
        let pk_hex = hex_encode(kp.public_key().as_ref());
        t.owner_public_key_hex = Some(pk_hex);
        let payload = canonical_contract_transition_payload(&t).unwrap();
        let sig = kp.sign(&payload);
        t.signature_hex = Some(hex_encode(sig.as_ref()));
        t
    }

    fn setup_suite_repo() -> (
        tempfile::TempDir,
        String,
        Vec<ProofDef>,
        RepositoryContract,
        ProfileDeclaration,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".github/workflows")).unwrap();
        fs::create_dir_all(root.join("tests")).unwrap();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("README.md"), "# Demo\n").unwrap();
        fs::write(
            root.join(".github/workflows/ci.yml"),
            "name: CI\non: [pull_request]\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - run: decapod validate\n",
        )
        .unwrap();
        fs::write(root.join("src/auth.py"), "MODE = 'local'\n").unwrap();
        fs::write(
            root.join("tests/test_login.py"),
            "import unittest\nclass T(unittest.TestCase):\n    def test_local(self): self.assertTrue(True)\n",
        )
        .unwrap();
        fs::write(
            root.join("tests/test_sibling.py"),
            "import unittest\nclass S(unittest.TestCase):\n    def test_sibling(self): self.assertTrue(True)\n",
        )
        .unwrap();
        git(root, &["init", "-b", "main"]);
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "base"]);
        let base_sha = git(root, &["rev-parse", "HEAD"]);
        let cmds = vec![ProofDef {
            name: "unit-suite".into(),
            command: "/usr/bin/python3".into(),
            args: vec![
                "-m".into(),
                "unittest".into(),
                "discover".into(),
                "-s".into(),
                "tests".into(),
                "-p".into(),
                "test_*.py".into(),
            ],
            description: "Python unittest suite".into(),
            required: true,
        }];
        let mut contract = RepositoryContract {
            canonical_local_target: true,
            reviewed_commands_digest: String::new(),
            source_coverage: vec![SourceCoverage {
                source: ".github/workflows/ci.yml".into(),
                commands: vec!["unit-suite".into()],
                ci_only: false,
                reason: None,
            }],
            executions: BTreeMap::from([(
                "unit-suite".into(),
                RepositoryExecution {
                    program: "/usr/bin/python3".into(),
                    toolchain_files: BTreeMap::from([("python".into(), "/usr/bin/python3".into())]),
                    environment: BTreeMap::new(),
                    directory: ".".into(),
                    timeout_seconds: 30,
                    platforms: BTreeMap::new(),
                },
            )]),
            targets: BTreeMap::new(),
            non_verification_paths: Vec::new(),
        };
        contract.reviewed_commands_digest = command_contract_digest(&cmds, &contract).unwrap();
        let decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: discover_source_inventory(root).unwrap().digest().unwrap(),
        };
        (dir, base_sha, cmds, contract, decl)
    }

    fn base_transition(base_sha: &str, retired_sha256: &str) -> ProofContractTransition {
        ProofContractTransition {
            schema: CONTRACT_TRANSITION_SCHEMA.to_string(),
            accepted_base_sha: base_sha.to_string(),
            retired_verifier_path: "tests/test_login.py".to_string(),
            retired_verifier_sha256: retired_sha256.to_string(),
            replacement_verifier_path: "tests/test_login.py".to_string(),
            owner_decision_ref: "https://github.com/DecapodLabs/darkmatter/issues/293".to_string(),
            reason: "Owner authorized mandatory GitHub sign-in gate replacing Local User default"
                .to_string(),
            owner_public_key_hex: None,
            signature_hex: None,
        }
    }

    #[test]
    fn contract_transition_schema_validation_rejects_malformed_fields() {
        let valid_sha = "a".repeat(40);
        let valid_digest = "b".repeat(64);
        let good = base_transition(&valid_sha, &valid_digest);
        validate_contract_transitions_schema(std::slice::from_ref(&good)).unwrap();

        let mut bad_schema = good.clone();
        bad_schema.schema = "decapod.contract-transition.v99".into();
        assert!(validate_contract_transitions_schema(&[bad_schema]).is_err());

        let mut bad_oid = good.clone();
        bad_oid.accepted_base_sha = "ABCDEF".into();
        assert!(validate_contract_transitions_schema(&[bad_oid]).is_err());

        let mut bad_path = good.clone();
        bad_path.retired_verifier_path = "../escape.py".into();
        assert!(validate_contract_transitions_schema(&[bad_path]).is_err());

        let mut bad_decapod_path = good.clone();
        bad_decapod_path.replacement_verifier_path = ".decapod/config.toml".into();
        assert!(validate_contract_transitions_schema(&[bad_decapod_path]).is_err());

        let mut upper_digest = good.clone();
        upper_digest.retired_verifier_sha256 = "B".repeat(64);
        assert!(validate_contract_transitions_schema(&[upper_digest]).is_err());

        let mut empty_ref = good.clone();
        empty_ref.owner_decision_ref = "   ".into();
        assert!(validate_contract_transitions_schema(&[empty_ref]).is_err());

        let mut half_signed = good.clone();
        half_signed.owner_public_key_hex = Some("c".repeat(64));
        assert!(validate_contract_transitions_schema(&[half_signed]).is_err());

        assert!(validate_contract_transition_owner_keys(&["c".repeat(64)]).is_ok());
        assert!(validate_contract_transition_owner_keys(&["C".repeat(64)]).is_err());
        assert!(
            validate_contract_transition_owner_keys(&["c".repeat(64), "c".repeat(64)]).is_err()
        );
    }

    #[test]
    fn contract_transition_negative_controls_fail_closed_and_preserve_sibling_overlays() {
        let (dir, base_sha, cmds, contract, decl) = setup_suite_repo();
        let root = dir.path();
        let (owner_kp, owner_pk) = gen_keypair();
        let (attacker_kp, _attacker_pk) = gen_keypair();
        let retired_sha256 = sha256_hex(&fs::read(root.join("tests/test_login.py")).unwrap());

        // Candidate modifies BOTH tests/test_login.py AND tests/test_sibling.py.
        fs::write(
            root.join("tests/test_login.py"),
            "import unittest\nclass T(unittest.TestCase):\n    def test_github_gate(self): self.assertTrue(True)\n",
        )
        .unwrap();
        fs::write(
            root.join("tests/test_sibling.py"),
            "import unittest\nclass S(unittest.TestCase):\n    def test_sibling(self): pass\n",
        )
        .unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "candidate edits both tests"]);
        let head_sha = git(root, &["rev-parse", "HEAD"]);

        let eval = |inputs: ContractTransitionInputs<'_>| {
            verify_accepted_transition_mode_with_contract_transitions(
                root,
                &base_sha,
                &head_sha,
                Some(&decl),
                Some(&decl),
                &cmds,
                &cmds,
                Some(&contract),
                Some(&contract),
                transition_approval::ApprovalInput {
                    ci_local: false,
                    signed: None,
                    cloud_decision: None,
                    ci_target: None,
                },
                inputs,
            )
        };

        // 1. Default (no transitions): BOTH files remain in base_verifier_paths.
        let default_mode = eval(ContractTransitionInputs::default()).unwrap();
        assert_eq!(
            default_mode,
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths: BTreeSet::from([
                    "tests/test_login.py".to_string(),
                    "tests/test_sibling.py".to_string(),
                ]),
                overlay_package_json_scripts: false,
                applied_contract_transitions: Vec::new(),
            }
        );

        // 2. Candidate-only unsigned transition FAILS CLOSED.
        let unsigned = base_transition(&base_sha, &retired_sha256);
        let err = eval(ContractTransitionInputs {
            accepted_owner_keys: std::slice::from_ref(&owner_pk),
            accepted_transitions: &[],
            candidate_transitions: std::slice::from_ref(&unsigned),
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("ACCEPTED_BASE_VERIFIER_FAILED"), "{err}");
        assert!(err.contains("CONTRACT_TRANSITION_UNAUTHORIZED"), "{err}");

        // 3. Candidate self-signed with untrusted key (not pinned in accepted base) FAILS CLOSED.
        let attacker_signed =
            sign_transition(&attacker_kp, base_transition(&base_sha, &retired_sha256));
        let err = eval(ContractTransitionInputs {
            accepted_owner_keys: std::slice::from_ref(&owner_pk),
            accepted_transitions: &[],
            candidate_transitions: std::slice::from_ref(&attacker_signed),
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("ACCEPTED_BASE_VERIFIER_FAILED"), "{err}");
        assert!(
            err.contains("CONTRACT_TRANSITION_UNTRUSTED_OWNER_KEY"),
            "{err}"
        );

        // 4. Forged Ed25519 signature under accepted owner key FAILS CLOSED.
        let mut forged = sign_transition(&owner_kp, base_transition(&base_sha, &retired_sha256));
        forged.reason = "tampered reason after signing".to_string();
        let err = eval(ContractTransitionInputs {
            accepted_owner_keys: std::slice::from_ref(&owner_pk),
            accepted_transitions: &[],
            candidate_transitions: std::slice::from_ref(&forged),
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("ACCEPTED_BASE_VERIFIER_FAILED"), "{err}");
        assert!(
            err.contains("CONTRACT_TRANSITION_SIGNATURE_INVALID"),
            "{err}"
        );

        // 5. Wrong accepted_base_sha FAILS CLOSED.
        let wrong_base =
            sign_transition(&owner_kp, base_transition(&"0".repeat(40), &retired_sha256));
        let err = eval(ContractTransitionInputs {
            accepted_owner_keys: std::slice::from_ref(&owner_pk),
            accepted_transitions: &[],
            candidate_transitions: std::slice::from_ref(&wrong_base),
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("ACCEPTED_BASE_VERIFIER_FAILED"), "{err}");
        assert!(
            err.contains("CONTRACT_TRANSITION_BASE_SHA_MISMATCH"),
            "{err}"
        );

        // 6. Wrong retired_verifier_sha256 FAILS CLOSED.
        let wrong_digest = sign_transition(&owner_kp, base_transition(&base_sha, &"f".repeat(64)));
        let err = eval(ContractTransitionInputs {
            accepted_owner_keys: std::slice::from_ref(&owner_pk),
            accepted_transitions: &[],
            candidate_transitions: std::slice::from_ref(&wrong_digest),
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("ACCEPTED_BASE_VERIFIER_FAILED"), "{err}");
        assert!(err.contains("CONTRACT_TRANSITION_DIGEST_MISMATCH"), "{err}");

        // 7. Missing replacement_verifier_path in candidate tree FAILS CLOSED.
        let mut missing_rep = base_transition(&base_sha, &retired_sha256);
        missing_rep.replacement_verifier_path = "tests/test_does_not_exist.py".to_string();
        let missing_rep = sign_transition(&owner_kp, missing_rep);
        let err = eval(ContractTransitionInputs {
            accepted_owner_keys: std::slice::from_ref(&owner_pk),
            accepted_transitions: &[],
            candidate_transitions: std::slice::from_ref(&missing_rep),
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("ACCEPTED_BASE_VERIFIER_FAILED"), "{err}");
        assert!(
            err.contains("CONTRACT_TRANSITION_REPLACEMENT_MISSING"),
            "{err}"
        );

        // 8. Existing but Pass-2-uncovered replacement_verifier_path (README.md) FAILS CLOSED.
        let mut uncovered_rep = base_transition(&base_sha, &retired_sha256);
        uncovered_rep.replacement_verifier_path = "README.md".to_string();
        let uncovered_rep = sign_transition(&owner_kp, uncovered_rep);
        let err = eval(ContractTransitionInputs {
            accepted_owner_keys: std::slice::from_ref(&owner_pk),
            accepted_transitions: &[],
            candidate_transitions: std::slice::from_ref(&uncovered_rep),
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("ACCEPTED_BASE_VERIFIER_FAILED"), "{err}");
        assert!(
            err.contains("CONTRACT_TRANSITION_REPLACEMENT_UNCOVERED"),
            "{err}"
        );

        // 9. Valid owner-signed transition for tests/test_login.py excludes ONLY tests/test_login.py
        //    while KEEPING unaffected sibling tests/test_sibling.py in base_verifier_paths!
        let valid_signed = sign_transition(&owner_kp, base_transition(&base_sha, &retired_sha256));
        let mode = eval(ContractTransitionInputs {
            accepted_owner_keys: std::slice::from_ref(&owner_pk),
            accepted_transitions: &[],
            candidate_transitions: std::slice::from_ref(&valid_signed),
        })
        .expect("valid owner-signed transition must succeed");
        match mode {
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths,
                overlay_package_json_scripts,
                applied_contract_transitions,
            } => {
                assert!(!overlay_package_json_scripts);
                assert_eq!(
                    base_verifier_paths,
                    BTreeSet::from(["tests/test_sibling.py".to_string()]),
                    "unaffected sibling verifier MUST still be overlaid in Pass 1"
                );
                assert_eq!(applied_contract_transitions.len(), 1);
                let applied = &applied_contract_transitions[0];
                assert_eq!(applied.schema, CONTRACT_TRANSITION_SCHEMA);
                assert_eq!(applied.accepted_base_sha, base_sha);
                assert_eq!(applied.retired_verifier_path, "tests/test_login.py");
                assert_eq!(applied.retired_verifier_sha256, retired_sha256);
                assert_eq!(applied.replacement_verifier_path, "tests/test_login.py");
                assert_eq!(applied.authority_basis, "owner_ed25519_signed");
                assert_eq!(
                    applied.owner_public_key_hex.as_deref(),
                    Some(owner_pk.as_str())
                );
                assert!(applied.transition_digest.starts_with("sha256:"));
            }
            other => panic!("expected DualRootRequired with audit trail, got {other:?}"),
        }
    }

    #[test]
    fn contract_transition_supports_retire_and_replace_deletion_and_policy_signers_trust_root() {
        let (dir, _initial_sha, cmds, contract, _decl) = setup_suite_repo();
        let root = dir.path();
        let (owner_kp, owner_pk) = gen_keypair();

        // Pin owner key via accepted-base .decapod/repository-policy-signers.json.
        fs::create_dir_all(root.join(".decapod")).unwrap();
        fs::write(
            root.join(".decapod/repository-policy-signers.json"),
            serde_json::json!({
                "schema": "decapod.repository-policy-signers.v1",
                "keys": { "owner-1": owner_pk }
            })
            .to_string(),
        )
        .unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "-m", "pin owner key in accepted base"]);
        let base_sha = git(root, &["rev-parse", "HEAD"]);
        let decl = ProfileDeclaration {
            id: REQUIRED_PROFILE.into(),
            reviewed_sources_digest: discover_source_inventory(root).unwrap().digest().unwrap(),
        };
        let retired_sha256 = sha256_hex(&fs::read(root.join("tests/test_login.py")).unwrap());

        // Candidate DELETES tests/test_login.py and adds replacement tests/test_github_signin.py!
        fs::remove_file(root.join("tests/test_login.py")).unwrap();
        let replacement_body = "import unittest\nclass G(unittest.TestCase):\n    def test_signin(self): self.assertTrue(True)\n";
        fs::write(root.join("tests/test_github_signin.py"), replacement_body).unwrap();
        git(root, &["add", "-A"]);
        git(
            root,
            &[
                "commit",
                "-m",
                "retire test_login.py and replace with test_github_signin.py",
            ],
        );
        let head_sha = git(root, &["rev-parse", "HEAD"]);

        let mut transition = base_transition(&base_sha, &retired_sha256);
        transition.replacement_verifier_path = "tests/test_github_signin.py".to_string();
        let signed = sign_transition(&owner_kp, transition);

        // Without transition, deletion fails closed with ACCEPTED_VERIFIER_DELETED.
        let unapproved_err = verify_accepted_transition_mode_with_contract_transitions(
            root,
            &base_sha,
            &head_sha,
            Some(&decl),
            Some(&decl),
            &cmds,
            &cmds,
            Some(&contract),
            Some(&contract),
            transition_approval::ApprovalInput {
                ci_local: false,
                signed: None,
                cloud_decision: None,
                ci_target: None,
            },
            ContractTransitionInputs::default(),
        )
        .unwrap_err()
        .to_string();
        assert!(
            unapproved_err.contains("ACCEPTED_VERIFIER_DELETED"),
            "{unapproved_err}"
        );

        // With owner-signed transition (trust root from accepted-base repository-policy-signers.json),
        // deletion + replacement is admitted cleanly with full provenance!
        let mode = verify_accepted_transition_mode_with_contract_transitions(
            root,
            &base_sha,
            &head_sha,
            Some(&decl),
            Some(&decl),
            &cmds,
            &cmds,
            Some(&contract),
            Some(&contract),
            transition_approval::ApprovalInput {
                ci_local: false,
                signed: None,
                cloud_decision: None,
                ci_target: None,
            },
            ContractTransitionInputs {
                accepted_owner_keys: &[],
                accepted_transitions: &[],
                candidate_transitions: std::slice::from_ref(&signed),
            },
        )
        .expect("retire-and-replace transition signed by accepted-base policy signer must succeed");
        match mode {
            TransitionExecutionMode::DualRootRequired {
                base_verifier_paths,
                applied_contract_transitions,
                ..
            } => {
                assert!(base_verifier_paths.is_empty());
                assert_eq!(applied_contract_transitions.len(), 1);
                assert_eq!(
                    applied_contract_transitions[0].replacement_verifier_path,
                    "tests/test_github_signin.py"
                );
                assert_eq!(
                    applied_contract_transitions[0].replacement_verifier_sha256,
                    sha256_hex(replacement_body.as_bytes())
                );
                assert_eq!(
                    applied_contract_transitions[0].authority_basis,
                    "owner_ed25519_signed"
                );
            }
            other => panic!("expected DualRootRequired with applied transition, got {other:?}"),
        }
    }
}
