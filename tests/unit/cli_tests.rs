// Moved from src/decapod/cli.rs
use super::{BackendType, RepoContext};

#[test]
fn readiness_snapshot_handoff_flags_are_explicit_and_unambiguous() {
    use super::{Cli, Command};
    use clap::Parser;
    assert!(
        matches!(Cli::try_parse_from(["decapod", "validate", "--snapshot-prepare"]).unwrap().command,
        Command::Validate(value) if value.snapshot_prepare && value.snapshot_resume.is_none())
    );
    assert!(matches!(Cli::try_parse_from([
        "decapod", "validate", "--snapshot-resume", "/private/handoff.json",
        "--provider-artifacts", "/private/artifacts"
    ]).unwrap().command, Command::Validate(value)
        if !value.snapshot_prepare && value.snapshot_resume.is_some() && value.provider_artifacts.is_some()));
    assert!(
        Cli::try_parse_from([
            "decapod",
            "validate",
            "--snapshot-prepare",
            "--snapshot-resume",
            "/private/handoff.json"
        ])
        .is_err()
    );
    assert!(
        Cli::try_parse_from([
            "decapod",
            "validate",
            "--provider-artifacts",
            "/private/artifacts"
        ])
        .is_err()
    );
}

#[test]
fn snapshot_adoption_is_explicit_and_cannot_mix_with_proof_import() {
    use super::{Cli, Command};
    use clap::Parser;
    let sha = "1234567890123456789012345678901234567890";
    assert!(matches!(Cli::try_parse_from([
        "decapod", "validate", "--snapshot-resume", "/private/prior.json",
        "--snapshot-adopt", sha
    ]).unwrap().command, Command::Validate(value) if value.snapshot_adopt.as_deref() == Some(sha)));
    assert!(Cli::try_parse_from(["decapod", "validate", "--snapshot-adopt", sha]).is_err());
    assert!(
        Cli::try_parse_from([
            "decapod",
            "validate",
            "--snapshot-resume",
            "/private/prior.json",
            "--snapshot-adopt",
            sha,
            "--provider-artifacts",
            "/private/artifacts"
        ])
        .is_err()
    );
}

#[test]
fn backend_field_selects_the_repository_backend() {
    let mut context = RepoContext {
        backend: Some(BackendType::Cloud),
        ..RepoContext::default()
    };
    assert_eq!(context.effective_backend(), BackendType::Cloud);

    context.backend = Some(BackendType::Local);
    assert_eq!(context.effective_backend(), BackendType::Local);
}

#[test]
fn setting_backend_selects_the_canonical_config_field() {
    let mut context = RepoContext::default();
    context.set_backend(BackendType::Cloud);
    assert_eq!(context.backend, Some(BackendType::Cloud));
    assert_eq!(context.effective_backend(), BackendType::Cloud);
}

#[test]
fn governance_lifecycle_requires_explicit_boundary_and_falsifiable_claims() {
    use super::{ArtifactsCli, ArtifactsCommand, Cli, Command, GovernCli, GovernCommand};
    use clap::Parser;
    let parsed = Cli::try_parse_from([
        "decapod",
        "govern",
        "artifacts",
        "begin-pr",
        "--id",
        "change-7",
        "--base-branch",
        "master",
    ])
    .unwrap();
    assert!(matches!(parsed.command,
        Command::Govern(GovernCli { command: GovernCommand::Artifacts(ArtifactsCli {
            command: ArtifactsCommand::BeginPr { id, base_branch },
        }) }) if id == "change-7" && base_branch == "master"));
    assert!(
        Cli::try_parse_from([
            "decapod",
            "govern",
            "artifacts",
            "begin-pr",
            "--id",
            "change-7",
        ])
        .is_err()
    );
    assert!(
        Cli::try_parse_from([
            "decapod",
            "govern",
            "artifacts",
            "claim",
            "--id",
            "claim-7",
            "--statement",
            "All authored commits are covered",
            "--status",
            "supported",
        ])
        .is_err()
    );
    assert!(
        Cli::try_parse_from([
            "decapod",
            "govern",
            "artifacts",
            "claim",
            "--id",
            "claim-7",
            "--statement",
            "All authored commits are covered",
            "--falsifier",
            "A missing checkpoint",
            "--status",
            "done",
        ])
        .is_err()
    );
}

#[test]
fn governance_checkpoint_accepts_cumulative_proof_references() {
    use super::{ArtifactsCli, ArtifactsCommand, Cli, Command, GovernCli, GovernCommand};
    use clap::Parser;
    let parsed = Cli::try_parse_from([
        "decapod",
        "govern",
        "artifacts",
        "checkpoint",
        "--id",
        "checkpoint-2",
        "--summary",
        "Publication proof",
        "--proof-ref",
        "test:first",
        "--proof-ref",
        "test:second",
    ])
    .unwrap();
    assert!(matches!(parsed.command,
        Command::Govern(GovernCli { command: GovernCommand::Artifacts(ArtifactsCli {
            command: ArtifactsCommand::Checkpoint { proof_refs, .. },
        }) }) if proof_refs == ["test:first", "test:second"]));
    let verify = Cli::try_parse_from([
        "decapod",
        "govern",
        "artifacts",
        "verify-checkpoints",
        "--base-branch",
        "origin/master",
    ])
    .unwrap();
    assert!(matches!(verify.command,
        Command::Govern(GovernCli { command: GovernCommand::Artifacts(ArtifactsCli {
            command: ArtifactsCommand::VerifyCheckpoints { head_ref, .. },
        }) }) if head_ref == "HEAD"));
}

#[test]
fn governance_obligation_resolution_requires_explicit_proof() {
    use super::{ArtifactsCli, ArtifactsCommand, Cli, Command, GovernCli, GovernCommand};
    use clap::Parser;
    assert!(
        Cli::try_parse_from([
            "decapod",
            "govern",
            "artifacts",
            "resolve-obligation",
            "--id",
            "claim:open-1",
            "--resolution",
            "The falsifier was tested",
        ])
        .is_err()
    );
    let parsed = Cli::try_parse_from([
        "decapod",
        "govern",
        "artifacts",
        "resolve-obligation",
        "--id",
        "claim:open-1",
        "--resolution",
        "The falsifier was tested",
        "--proof-ref",
        "test:first",
        "--proof-ref",
        "test:second",
    ])
    .unwrap();
    assert!(matches!(parsed.command,
        Command::Govern(GovernCli { command: GovernCommand::Artifacts(ArtifactsCli {
            command: ArtifactsCommand::ResolveObligation { id, proof_refs, .. },
        }) }) if id == "claim:open-1" && proof_refs == ["test:first", "test:second"]));
}

#[test]
fn init_buildkite_preflights_distinguishes_omitted_true_and_false() {
    use super::{Cli, Command, InitCommand};
    use clap::Parser;

    for surface in [vec!["decapod", "init"], vec!["decapod", "init", "with"]] {
        for (option, expected) in [
            (vec![], None),
            (vec!["--validation-buildkite-preflights"], Some(true)),
            (vec!["--validation-buildkite-preflights=true"], Some(true)),
            (vec!["--validation-buildkite-preflights=false"], Some(false)),
            (
                vec!["--validation-buildkite-preflights", "false"],
                Some(false),
            ),
        ] {
            let mut args = surface.clone();
            args.extend(option);
            let parsed = Cli::try_parse_from(args).expect("parse init provider option");
            let Command::Init(init) = parsed.command else {
                panic!("expected init");
            };
            let actual = match init.command {
                Some(InitCommand::With(with)) => with.validation_buildkite_preflights,
                None => init.validation_buildkite_preflights,
                _ => panic!("expected init or init with"),
            };
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn init_buildkite_preflights_rejects_non_boolean_values() {
    use super::Cli;
    use clap::Parser;

    for surface in [vec!["decapod", "init"], vec!["decapod", "init", "with"]] {
        let mut args = surface;
        args.push("--validation-buildkite-preflights=disabled");
        assert!(Cli::try_parse_from(args).is_err());
    }
}

#[test]
fn project_check_is_explicit_and_does_not_change_validate_scope() {
    use super::{Cli, Command, GovernCli, GovernCommand};
    use clap::{CommandFactory, Parser};
    let parsed = Cli::try_parse_from([
        "decapod",
        "govern",
        "project-check",
        "--refresh-specs",
        "--format",
        "json",
    ])
    .unwrap();
    assert!(
        matches!(parsed.command, Command::Govern(GovernCli { command: GovernCommand::ProjectCheck(check) }) if check.refresh_specs && check.format == "json")
    );
    assert!(matches!(
        Cli::try_parse_from(["decapod", "validate"])
            .unwrap()
            .command,
        Command::Validate(_)
    ));
    let help = Cli::command().render_long_help().to_string();
    assert!(!help.contains("__project-check-worker"));
}

#[test]
fn immutable_checkpoint_range_can_keep_its_named_target_binding() {
    use super::{ArtifactsCli, ArtifactsCommand, Cli, Command, GovernCli, GovernCommand};
    use clap::Parser;
    let parsed = Cli::try_parse_from([
        "decapod",
        "govern",
        "artifacts",
        "verify-checkpoints",
        "--base-branch",
        "0123456789012345678901234567890123456789",
        "--head-ref",
        "1123456789012345678901234567890123456789",
        "--target-base",
        "master",
    ])
    .unwrap();
    assert!(
        matches!(parsed.command, Command::Govern(GovernCli { command: GovernCommand::Artifacts(ArtifactsCli { command: ArtifactsCommand::VerifyCheckpoints { target_base: Some(target), .. } }) }) if target == "master")
    );
}

#[test]
fn prerequisite_bootstrap_guidance_holds_publication_for_full_validation() {
    let source = include_str!("../../src/decapod/core/assets.rs");
    assert!(source.contains("decapod docs ingest && decapod session acquire"));
    assert!(!source.contains("decapod docs ingest && decapod govern project-check"));
    assert!(!source.contains("decapod docs ingest && decapod validate && decapod session acquire"));
    assert!(source.contains("including a draft"));
    assert!(source.contains("its success is never permission to create a PR"));
    assert!(source.contains("The eventual PR uses this same workspace branch"));
    assert!(source.contains("It does not create a temporary preflight branch"));
    assert!(source.contains("Work branch pushes and iteration are allowed before preflight"));
    assert!(
        source.contains("intent is converged, the branch is mergeable into the accepted target")
    );
    assert!(source.contains("accepted-target change invalidates earlier readiness"));
}

#[test]
fn workspace_publish_rpc_rejects_snapshot_adoption_instead_of_ignoring_it() {
    let params = serde_json::json!({
        "snapshot_resume": "/private/handoff.json",
        "snapshot_adopt": "1234567890123456789012345678901234567890"
    });
    assert!(serde_json::from_value::<crate::core::rpc::WorkspacePublishParams>(params).is_err());
}

#[test]
fn exceptional_rbac_grants_are_explicit_per_actor_and_permission() {
    let mut rbac = super::GovernanceRbac::default();
    assert!(!rbac.allows("operator", "todo.journal.repair"));
    assert!(!rbac.allows("operator", "validate.bypass"));
    rbac.actor_roles
        .insert("operator".into(), vec!["maintainer".into()]);
    rbac.journal_repair_roles.push("maintainer".into());
    assert!(rbac.allows("operator", "todo.journal.repair"));
    assert!(!rbac.allows("operator", "todo.legacy.reconcile"));
    rbac.legacy_todo_reconcile_roles.push("maintainer".into());
    assert!(rbac.allows("operator", "todo.legacy.reconcile"));
    assert!(!rbac.allows("different-agent", "todo.legacy.reconcile"));
    assert!(!rbac.allows("operator", "validate.bypass"));
    assert!(!rbac.allows("different-agent", "todo.journal.repair"));
    assert!(!rbac.allows("operator", "unrecognized.operation"));
    rbac.validation_bypass_roles.push("maintainer".into());
    assert!(rbac.allows("operator", "validate.bypass"));
    let encoded = toml::to_string(&rbac).unwrap();
    let restored: super::GovernanceRbac = toml::from_str(&encoded).unwrap();
    assert!(restored.allows("operator", "validate.bypass"));
    assert!(restored.allows("operator", "todo.legacy.reconcile"));
}

#[test]
fn legacy_reconciliation_cli_requires_exact_review_before_preparation() {
    use super::Cli;
    use clap::Parser;
    assert!(Cli::try_parse_from(["decapod", "todo", "journal", "reconcile-legacy"]).is_ok());
    assert!(
        Cli::try_parse_from([
            "decapod",
            "todo",
            "journal",
            "reconcile-legacy",
            "--prepare-only"
        ])
        .is_err()
    );
    assert!(
        Cli::try_parse_from([
            "decapod",
            "todo",
            "journal",
            "reconcile-legacy",
            "--source",
            "/tmp/arbitrary.db"
        ])
        .is_err()
    );
}

#[test]
fn validation_bypass_cli_requires_an_explicit_reason() {
    use super::{Cli, Command};
    use clap::Parser;
    assert!(Cli::try_parse_from(["decapod", "validate", "--bypass-validation"]).is_err());
    assert!(Cli::try_parse_from(["decapod", "validate", "--bypass-reason", "exception"]).is_err());
    let parsed = Cli::try_parse_from([
        "decapod",
        "validate",
        "--bypass-validation",
        "--bypass-reason",
        "reviewed local exception",
    ])
    .unwrap();
    assert!(matches!(parsed.command, Command::Validate(c)
        if c.bypass_validation && c.bypass_reason.as_deref() == Some("reviewed local exception")));
}

#[test]
fn laya_is_disabled_without_explicit_repository_policy() {
    let config = super::DecapodProjectConfig::default();
    assert_eq!(
        config.laya.mode,
        crate::core::laya_readiness::Mode::Disabled
    );
    let serialized = toml::to_string(&config).unwrap();
    assert!(!serialized.contains("[laya]"));
}

#[test]
fn cloud_knowledge_ref_defaults_to_main_and_preserves_tags() {
    use super::{Cli, CloudCli, CloudCommand, Command};
    use clap::Parser;
    for (arg, expected) in [
        (None, "refs/heads/main"),
        (Some("refs/tags/v1"), "refs/tags/v1"),
    ] {
        let args = ["decapod", "cloud", "knowledge-ref"].into_iter().chain(arg);
        let parsed = Cli::try_parse_from(args).unwrap();
        assert!(matches!(parsed.command, Command::Cloud(CloudCli {
            command: CloudCommand::KnowledgeRef { reference }, ..
        }) if reference == expected));
    }
}

#[test]
fn cloud_revoke_device_id_accepts_hyphen_prefixed_jwk_thumbprint() {
    use super::{Cli, CloudCli, CloudCommand, Command};
    use clap::Parser;

    // RFC 7638 base64url JWK thumbprints can begin with '-' (1/64 probability),
    // which clap rejects as an unknown flag unless `allow_hyphen_values = true`.
    for thumbprint in [
        "-Sabcdef0123456789-_XYZ",
        "-_-jkt-leading-hyphen",
        "k_normal_jkt",
    ] {
        let parsed = Cli::try_parse_from(["decapod", "cloud", "revoke", "--device-id", thumbprint])
            .expect("cloud revoke --device-id must accept hyphen-prefixed base64url thumbprints");
        assert!(matches!(
            parsed.command,
            Command::Cloud(CloudCli {
                command: CloudCommand::Revoke {
                    device_id: Some(ref id),
                    ..
                },
                ..
            }) if id == thumbprint
        ));
    }
}

#[test]
fn darkmatter_backend_aliases_resolve_to_one_hosted_target() {
    use clap::ValueEnum;
    for name in ["darkmatter", "cloud"] {
        let cfg = super::DecapodProjectConfig::parse(&format!("[repo]\nbackend = \"{name}\"\n"))
            .expect("hosted selector");
        assert_eq!(cfg.repo.effective_backend(), BackendType::Cloud);
        assert_eq!(BackendType::from_str(name, false), Ok(BackendType::Cloud));
        let serialized = toml::to_string(&cfg.repo).unwrap();
        assert!(serialized.contains("backend = \"darkmatter\""));
    }
    assert_eq!(
        RepoContext::default().effective_backend(),
        BackendType::Local
    );
    assert!(super::DecapodProjectConfig::parse("[repo]\nbackend = \"unknown\"").is_err());
}

#[test]
fn state_backend_selector_coexists_with_local_and_darkmatter() {
    use clap::ValueEnum;
    for name in ["local", "state", "sidecar"] {
        let cfg = super::DecapodProjectConfig::parse(&format!("[repo]\nbackend = \"{name}\"\n"))
            .expect("local/state backend selector");
        assert_eq!(cfg.repo.effective_backend(), BackendType::Local);
        assert!(cfg.repo.effective_backend().is_local());
        assert!(cfg.repo.effective_backend().is_state());
        assert!(!cfg.repo.effective_backend().is_cloud());
        assert!(!cfg.repo.effective_backend().is_sqlite());
        assert_eq!(BackendType::from_str(name, false), Ok(BackendType::Local));
        let serialized = toml::to_string(&cfg.repo).unwrap();
        assert!(serialized.contains("backend = \"local\""));
    }

    let sqlite_cfg = super::DecapodProjectConfig::parse("[repo]\nbackend = \"sqlite\"\n")
        .expect("explicit sqlite backend selector");
    assert_eq!(sqlite_cfg.repo.effective_backend(), BackendType::Sqlite);
    assert!(sqlite_cfg.repo.effective_backend().is_sqlite());
    assert!(!sqlite_cfg.repo.effective_backend().is_cloud());
    assert!(!sqlite_cfg.repo.effective_backend().is_local());
    assert!(sqlite_cfg.repo.effective_backend().is_offline_local());
    assert_eq!(
        BackendType::from_str("sqlite", false),
        Ok(BackendType::Sqlite)
    );
    let serialized_sqlite = toml::to_string(&sqlite_cfg.repo).unwrap();
    assert!(serialized_sqlite.contains("backend = \"sqlite\""));
}

#[test]
fn agent_routing_omitted_uses_sensible_defaults_and_omits_table_on_serialize() {
    let parsed = super::DecapodProjectConfig::parse(
        r#"
schema_version = "1.0.0"

[repo]
product_name = "example"
"#,
    )
    .expect("omitted [agent.routing] must parse cleanly");

    assert_eq!(parsed.agent.routing.orchestrator_policy, "primary_first");
    assert_eq!(parsed.agent.routing.primary, None);
    assert_eq!(parsed.agent.routing.secondary, None);
    assert_eq!(parsed.agent.routing.tertiary, None);
    assert!(parsed.agent.is_default());

    let serialized = toml::to_string(&parsed).expect("serialize default config");
    assert!(!serialized.contains("[agent]"));
    assert!(!serialized.contains("[agent.routing]"));
}

#[test]
fn agent_routing_valid_routes_and_policies_parse_cleanly() {
    let parsed = super::DecapodProjectConfig::parse(
        r#"
schema_version = "1.0.0"

[repo]
product_name = "example"

[agent.routing]
orchestrator_policy = "primary_first"

[agent.routing.primary]
harness = "antigravity"
model = "gemini-2.5-pro"

[agent.routing.secondary]
harness = "claude"
model = "claude-sonnet-4-5"

[agent.routing.tertiary]
harness = "pincher"
model = "meta/llama-3.3-70b-instruct"
"#,
    )
    .expect("valid [agent.routing] must parse cleanly");

    assert_eq!(parsed.agent.routing.orchestrator_policy, "primary_first");
    assert_eq!(
        parsed.agent.routing.primary,
        Some(super::AgentRouteTarget {
            harness: "antigravity".to_string(),
            model: Some("gemini-2.5-pro".to_string()),
            provider: None,
            endpoint: None,
            revision: None,
            digest: None,
            local_only: None,
        })
    );
    assert_eq!(
        parsed.agent.routing.secondary,
        Some(super::AgentRouteTarget {
            harness: "claude".to_string(),
            model: Some("claude-sonnet-4-5".to_string()),
            provider: None,
            endpoint: None,
            revision: None,
            digest: None,
            local_only: None,
        })
    );
    assert_eq!(
        parsed.agent.routing.tertiary,
        Some(super::AgentRouteTarget {
            harness: "pincher".to_string(),
            model: Some("meta/llama-3.3-70b-instruct".to_string()),
            provider: None,
            endpoint: None,
            revision: None,
            digest: None,
            local_only: None,
        })
    );
    assert!(!parsed.agent.is_default());

    let explicit = super::DecapodProjectConfig::parse(
        r#"
schema_version = "1.0.0"

[repo]
product_name = "example"

[agent.routing]
orchestrator_policy = "explicit_only"
primary = { harness = "codex" }
secondary = { harness = "custom_harness-1.0" }
"#,
    )
    .expect("explicit_only with codex and custom slug must parse cleanly");
    assert_eq!(explicit.agent.routing.orchestrator_policy, "explicit_only");
    assert_eq!(
        explicit
            .agent
            .routing
            .primary
            .as_ref()
            .map(|r| r.harness.as_str()),
        Some("codex")
    );
    assert_eq!(
        explicit
            .agent
            .routing
            .primary
            .as_ref()
            .and_then(|r| r.model.as_deref()),
        None
    );
    assert_eq!(
        explicit
            .agent
            .routing
            .secondary
            .as_ref()
            .map(|r| r.harness.as_str()),
        Some("custom_harness-1.0")
    );
}

#[test]
fn agent_routing_invalid_policy_harness_model_or_unknown_fields_fail_cleanly() {
    let cases = [
        (
            "unknown orchestrator_policy",
            r#"
[repo]
product_name = "example"
[agent.routing]
orchestrator_policy = "round_robin"
"#,
            "orchestrator_policy",
        ),
        (
            "empty harness",
            r#"
[repo]
product_name = "example"
[agent.routing.primary]
harness = ""
"#,
            "[agent.routing.primary].harness",
        ),
        (
            "uppercase harness slug",
            r#"
[repo]
product_name = "example"
[agent.routing.secondary]
harness = "Claude"
"#,
            "[agent.routing.secondary].harness",
        ),
        (
            "whitespace in harness slug",
            r#"
[repo]
product_name = "example"
[agent.routing.tertiary]
harness = "pincher nim"
"#,
            "[agent.routing.tertiary].harness",
        ),
        (
            "blank model",
            r#"
[repo]
product_name = "example"
[agent.routing.primary]
harness = "antigravity"
model = "   "
"#,
            "[agent.routing.primary].model",
        ),
        (
            "untrimmed model",
            r#"
[repo]
product_name = "example"
[agent.routing.primary]
harness = "antigravity"
model = " gemini-2.5-pro "
"#,
            "[agent.routing.primary].model",
        ),
        (
            "unknown field in agent.routing",
            r#"
[repo]
product_name = "example"
[agent.routing]
quaternary = { harness = "codex" }
"#,
            "unknown field",
        ),
    ];

    for (name, toml_src, expected_detail) in cases {
        let err = super::DecapodProjectConfig::parse(toml_src)
            .expect_err(&format!("{name} must fail schema parse"))
            .to_string();
        assert!(
            err.contains("INVALID_CONFIG_SCHEMA"),
            "{name}: missing INVALID_CONFIG_SCHEMA in {err}"
        );
        assert!(
            err.contains(expected_detail),
            "{name}: expected {expected_detail:?} in {err}"
        );
    }
}

#[test]
fn agent_routing_local_open_weight_fields_preserve_backward_compat_and_fail_closed_2940() {
    let legacy = super::DecapodProjectConfig::parse(
        r#"
schema_version = "1.0.0"

[repo]
product_name = "example"

[agent.routing.primary]
harness = "codex"
model = "local-open-weight-test-7b"
"#,
    )
    .expect("legacy routing must parse");
    let serialized_agent = toml::to_string(&legacy.agent).expect("serialize legacy agent routing");
    for absent in ["provider", "endpoint", "revision", "digest", "local_only"] {
        assert!(
            !serialized_agent.contains(absent),
            "must omit {absent} in agent.routing:\n{serialized_agent}"
        );
    }

    let valid_local = super::DecapodProjectConfig::parse(
        r#"
schema_version = "1.0.0"

[repo]
product_name = "example"

[agent.routing.primary]
harness = "codex"
model = "local-open-weight-test-7b"
provider = "openai_compatible"
endpoint = "http://127.0.0.1:8000"
revision = "rev-2026-01"
digest = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
local_only = true
"#,
    )
    .expect("valid local-only route must parse");
    let primary = valid_local.agent.routing.primary.unwrap();
    assert_eq!(primary.provider.as_deref(), Some("openai_compatible"));
    assert_eq!(primary.endpoint.as_deref(), Some("http://127.0.0.1:8000"));
    assert_eq!(primary.revision.as_deref(), Some("rev-2026-01"));
    assert_eq!(primary.local_only, Some(true));

    for (name, bad_toml, detail) in [
        (
            "local_only non-loopback",
            r#"
[repo]
product_name = "example"
[agent.routing.primary]
harness = "codex"
endpoint = "https://api.example.invalid/v1"
local_only = true
"#,
            "[agent.routing.primary].endpoint",
        ),
        (
            "bad digest",
            r#"
[repo]
product_name = "example"
[agent.routing.primary]
harness = "codex"
digest = "sha256:xyz"
"#,
            "[agent.routing.primary].digest",
        ),
    ] {
        let err = super::DecapodProjectConfig::parse(bad_toml)
            .expect_err(name)
            .to_string();
        assert!(err.contains("INVALID_CONFIG_SCHEMA"), "{name}: {err}");
        assert!(err.contains(detail), "{name}: {err}");
    }
}

#[test]
fn human_pr_review_is_an_independent_opt_in() {
    use super::GovernanceConfig;

    let defaults: GovernanceConfig = toml::from_str("").unwrap();
    assert!(!defaults.require_human_pr_review);
    assert!(
        !toml::to_string(&defaults)
            .unwrap()
            .contains("require_human_pr_review")
    );
    let required: GovernanceConfig = toml::from_str("require_human_pr_review = true").unwrap();
    let saved = toml::to_string(&required).unwrap();
    let restored: GovernanceConfig = toml::from_str(&saved).unwrap();
    assert!(restored.require_human_pr_review);
    assert!(!restored.standing_pr_merge);
    assert!(!restored.main_merge);
    assert!(defaults.merge_policy_widening(&restored).is_some());
    assert!(restored.merge_policy_widening(&defaults).is_none());
    assert!(toml::from_str::<GovernanceConfig>("require_human_pr_review = 1").is_err());
}

#[test]
fn project_plugins_allows_auto_route_requires_explicit_enabled_entry() {
    let mut cfg = super::ProjectPluginsConfig::default();
    cfg.pins
        .insert("official.qa-suite".to_string(), "1.0.0".to_string());
    cfg.pins
        .insert("official.fleet-ops".to_string(), "1.0.0".to_string());
    cfg.provider_overrides.insert(
        "selective_test".to_string(),
        "official.fleet-ops".to_string(),
    );
    cfg.provider_overrides
        .insert("eval".to_string(), "official.qa-suite".to_string());

    // Disabling plugins (`enabled = []`) while preserving pins & provider_overrides
    // MUST NOT activate auto-routing for any plugin.
    assert!(!cfg.allows_auto_route("official.qa-suite"));
    assert!(!cfg.allows_auto_route("official.fleet-ops"));

    // Enabling one listing admits ONLY that explicitly enabled listing (trimmed).
    cfg.enabled.push(" official.qa-suite ".to_string());
    assert!(cfg.allows_auto_route("official.qa-suite"));
    assert!(!cfg.allows_auto_route("official.fleet-ops"));
}
