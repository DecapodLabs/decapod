// Moved from src/decapod/lib.rs
use super::*;

#[test]
fn hidden_source_development_policy_is_preserved_without_generated_advertising() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir(directory.path().join(".decapod")).unwrap();
    let config = DecapodProjectConfig::default();
    let mut authored = toml::Value::try_from(&config).unwrap();
    authored
        .get_mut("repo")
        .unwrap()
        .as_table_mut()
        .unwrap()
        .insert("_allow_entrypoint_version_drift".into(), true.into());
    let path = directory.path().join(".decapod/config.toml");
    std::fs::write(&path, toml::to_string_pretty(&authored).unwrap()).unwrap();
    write_project_config(directory.path(), &config, false).unwrap();
    let preserved: toml::Value = toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(
        preserved["repo"]["_allow_entrypoint_version_drift"].as_bool(),
        Some(true)
    );
    assert!(
        !serde_json::to_string(&config)
            .unwrap()
            .contains("_allow_entrypoint_version_drift")
    );
    assert!(!directory.path().join("AGENTS.md").exists());
}

fn selector_result_for_input(options: &[&str], default: &[String], input: &[u8]) -> String {
    let mut selected = default
        .first()
        .and_then(|d| {
            options
                .iter()
                .position(|option| d.eq_ignore_ascii_case(option))
        })
        .unwrap_or(0);
    let mut typed = String::new();
    let mut index = 0;
    while index < input.len() {
        match input[index] {
            b'\r' | b'\n' => return selector_shown(options, selected, &typed),
            27 if input.get(index + 1) == Some(&b'[') => {
                match input.get(index + 2).copied() {
                    Some(b'A') => {
                        typed.clear();
                        selected = selected.checked_sub(1).unwrap_or_else(|| options.len() - 1);
                    }
                    Some(b'B') => {
                        typed.clear();
                        selected = (selected + 1) % options.len();
                    }
                    _ => {}
                }
                index += 3;
                continue;
            }
            byte => update_selector_from_byte(options, &mut selected, &mut typed, byte),
        }
        index += 1;
    }
    selector_shown(options, selected, &typed)
}

fn selector_render_for_input(
    options: &[&str],
    descriptions: Option<&[&str]>,
    default: &[String],
    input: &[u8],
) -> Vec<String> {
    let mut selected = selector_default_index(options, default).unwrap_or(0);
    let mut typed = String::new();
    let mut index = 0;
    while index < input.len() {
        match input[index] {
            b'\r' | b'\n' => break,
            27 if input.get(index + 1) == Some(&b'[') => {
                match input.get(index + 2).copied() {
                    Some(b'A') => {
                        typed.clear();
                        selected = selected.checked_sub(1).unwrap_or_else(|| options.len() - 1);
                    }
                    Some(b'B') => {
                        typed.clear();
                        selected = (selected + 1) % options.len();
                    }
                    _ => {}
                }
                index += 3;
                continue;
            }
            byte => update_selector_from_byte(options, &mut selected, &mut typed, byte),
        }
        index += 1;
    }
    selector_render_lines(
        options,
        descriptions,
        selected,
        selector_default_index(options, default),
        &typed,
        "    choice: ",
    )
}
use tempfile::tempdir;

#[test]
fn arrow_keys_move_selection_without_entering_input_text() {
    let default = vec!["Rust".to_string()];
    let selected = selector_result_for_input(LANGUAGES, &default, b"\x1b[B\x1b[B\x1b[A\n");

    assert_eq!(selected, "TypeScript");
    assert!(!selected.contains("\x1b"));
    assert!(!selected.contains("[B"));
}

#[test]
fn selector_render_tracks_current_selection() {
    let default = vec!["Python".to_string()];

    let default_lines = selector_render_for_input(LANGUAGES, None, &default, b"\n");
    assert_eq!(default_lines[0], "    choice: Python");
    assert!(
        default_lines
            .iter()
            .any(|line| line == "    > ✓  4. Python")
    );

    let typed_lines = selector_render_for_input(LANGUAGES, None, &default, b"go\n");
    assert_eq!(typed_lines[0], "    choice: go");
    assert!(typed_lines.iter().any(|line| line == "    >    5. Go"));

    let custom_lines = selector_render_for_input(LANGUAGES, None, &default, b"not-a-language\n");
    assert_eq!(custom_lines[0], "    choice: not-a-language");
}

#[test]
fn language_selector_limits_visible_options_and_marks_more_below() {
    let default = vec!["Rust".to_string()];

    let lines = selector_render_for_input(LANGUAGES, None, &default, b"\n");
    let option_lines = lines
        .iter()
        .filter(|line| line.contains(". "))
        .collect::<Vec<_>>();

    assert_eq!(option_lines.len(), SELECTOR_VISIBLE_OPTIONS);
    assert!(lines.iter().any(|line| line == "    ↓ more"));
    assert!(
        !lines
            .iter()
            .any(|line| line.contains(" 11. ") || line.contains(" 30. "))
    );
}

#[test]
fn language_selector_wraps_from_bottom_to_top() {
    let default = vec!["Other".to_string()];
    let selected = selector_result_for_input(LANGUAGES, &default, b"\x1b[B\n");

    assert_eq!(selected, "Rust");
}

#[test]
fn language_selector_shows_wrap_hint_at_bottom() {
    let default = vec!["Other".to_string()];

    let lines = selector_render_for_input(LANGUAGES, None, &default, b"\n");

    assert!(lines.iter().any(|line| line == "    ↑ more"));
    assert!(lines.iter().any(|line| line == "    ↓ wraps to 1"));
    assert!(lines.iter().any(|line| line == "    > ✓ 30. Other"));
}

#[test]
fn language_selector_numeric_typing_moves_selection_into_view() {
    let default = vec!["Rust".to_string()];

    let lines = selector_render_for_input(LANGUAGES, None, &default, b"30\n");

    assert_eq!(lines[0], "    choice: 30");
    assert!(lines.iter().any(|line| line == "    >   30. Other"));
    assert!(!lines.iter().any(|line| line.contains("  1. Rust")));
}

#[test]
fn language_selector_text_typing_moves_selection_into_view() {
    let default = vec!["Rust".to_string()];

    let lines = selector_render_for_input(LANGUAGES, None, &default, b"powershell\n");

    assert_eq!(lines[0], "    choice: powershell");
    assert!(lines.iter().any(|line| line == "    >   29. PowerShell"));
    assert!(!lines.iter().any(|line| line.contains("  1. Rust")));
}

#[test]
fn enter_accepts_inferred_default_language() {
    let default = vec!["Python".to_string()];
    let selected = selector_result_for_input(LANGUAGES, &default, b"\n");

    assert_eq!(selected, "Python");
}

#[test]
fn numeric_language_selection_targets_numbered_option() {
    let default = vec!["Rust".to_string()];
    let selected = selector_result_for_input(LANGUAGES, &default, b"4\n");

    assert_eq!(selected, "Python");
    assert_eq!(parse_language_choice(&selected), vec!["Python".to_string()]);
}

#[test]
fn typed_language_selection_targets_matching_language() {
    let default = vec!["Rust".to_string()];
    let selected = selector_result_for_input(LANGUAGES, &default, b"python\n");

    assert_eq!(selected, "Python");
    assert_eq!(parse_language_choice("python"), vec!["Python".to_string()]);
}

#[test]
fn selector_render_shows_one_navigable_option_list() {
    let default = vec!["cli".to_string()];
    let options = ARCH_DIRECTIONS
        .iter()
        .map(|(arch, _)| *arch)
        .collect::<Vec<_>>();
    let descriptions = ARCH_DIRECTIONS
        .iter()
        .map(|(_, description)| *description)
        .collect::<Vec<_>>();

    let lines = selector_render_for_input(&options, Some(&descriptions), &default, b"\x1b[B\n");

    assert_eq!(lines[0], "    choice: lambda");
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("Lambda/Serverless"))
            .count(),
        1
    );
    assert!(lines.iter().any(|line| line.starts_with("    >")));
}

#[test]
fn diagram_notation_selector_uses_terminal_readable_options() {
    let default = vec![String::from("ascii")];

    let lines = selector_render_for_input(
        DIAGRAM_NOTATION_OPTIONS,
        Some(DIAGRAM_NOTATION_DESCRIPTIONS),
        &default,
        b"\x1b[B\n",
    );

    assert_eq!(lines[0], "    choice: mermaid");
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("ASCII/text blocks"))
            .count(),
        0
    );
    assert!(lines.iter().any(|line| line.contains("Mermaid diagrams")));
}

#[test]
fn diagram_notation_choice_accepts_text_aliases() {
    assert_eq!(
        parse_diagram_style_choice("", InitDiagramStyle::Mermaid).unwrap(),
        InitDiagramStyle::Mermaid
    );
    assert_eq!(
        parse_diagram_style_choice("text", InitDiagramStyle::Mermaid).unwrap(),
        InitDiagramStyle::Ascii
    );
    assert_eq!(
        parse_diagram_style_choice("ascii/text", InitDiagramStyle::Mermaid).unwrap(),
        InitDiagramStyle::Ascii
    );
    assert_eq!(
        parse_diagram_style_choice("2", InitDiagramStyle::Ascii).unwrap(),
        InitDiagramStyle::Mermaid
    );
    assert!(parse_diagram_style_choice("plantuml", InitDiagramStyle::Ascii).is_err());
}

#[test]
fn comma_separated_language_selection_is_preserved() {
    assert_eq!(
        parse_language_choice("4, shell, typescript"),
        vec![
            "Python".to_string(),
            "Shell".to_string(),
            "TypeScript".to_string()
        ]
    );
}

#[test]
fn line_prompt_escape_backstop_strips_raw_ansi_sequences() {
    assert_eq!(
        strip_ansi_escape_sequences("^[[B\x1b[Bpython\x1b[A"),
        "^[[Bpython"
    );
}

#[test]
fn inferred_language_wins_over_architecture_recommendation_for_default() {
    assert_eq!(
        language_choice_seed(&["Python".to_string()], &["Rust".to_string()]),
        vec!["Python".to_string()]
    );
}

#[test]
fn mixed_scripts_repo_infers_multiple_languages_without_compiled_bias()
-> Result<(), error::DecapodError> {
    let tmp = tempdir().expect("tempdir");
    fs::write(tmp.path().join("task.py"), "print('ok')\n").expect("python fixture");
    fs::write(tmp.path().join("deploy.sh"), "#!/usr/bin/env bash\n").expect("shell fixture");
    fs::write(tmp.path().join("env.zsh"), "printenv\n").expect("zsh fixture");
    fs::write(tmp.path().join("tool.ts"), "export const ok = true;\n").expect("ts fixture");
    fs::write(tmp.path().join("probe.go"), "package main\n").expect("go fixture");

    let ctx = infer_repo_context(tmp.path())?;

    assert!(ctx.primary_languages.contains(&"go".to_string()));
    assert!(ctx.primary_languages.contains(&"python".to_string()));
    assert!(ctx.primary_languages.contains(&"shell".to_string()));
    assert!(ctx.primary_languages.contains(&"typescript".to_string()));
    assert_ne!(ctx.primary_languages, vec!["rust".to_string()]);
    Ok(())
}

#[test]
fn test_branch_contains_todo_ticket_id() {
    assert!(branch_contains_todo_ticket_id(
        "agent/unknown/bugs_01kvtvsvteg1t4ds"
    ));
    assert!(branch_contains_todo_ticket_id(
        "agent/unknown/bugs-01kvtvsvteg1t4ds"
    ));
    assert!(branch_contains_todo_ticket_id(
        "agent/unknown/feat-01kvtvsvteg1t4ds"
    ));
    assert!(branch_contains_todo_ticket_id(
        "agent/unknown/todo-01kvtr-plus-2-1782239277"
    ));
    assert!(!branch_contains_todo_ticket_id(
        "agent/unknown/some-feature-branch"
    ));
}

#[test]
fn dockerfile_orientation_separates_workspace_and_application_containers() {
    let mut packet = crate::core::rpc::OrientationPacket {
        reflection: None,
        security: None,
        knowledge: None,
        user_goal: "Dockerfile packaging".to_string(),
        task_id: None,
        governed_plan: crate::core::rpc::GovernedPlanContext {
            status: "missing".to_string(),
            path: ".decapod/governance.json#/sections/plan".to_string(),
            title: None,
            intent: None,
            state: None,
            todo_ids: vec![],
            proof_hooks: vec![],
            unresolved_items: vec![],
            forbidden_paths: vec![],
            file_touch_budget: None,
            task_binding: "not_available".to_string(),
            instruction_readiness: None,
            instruction_lineage: None,
            original_request: None,
            derived_duties: vec![],
            duty_summary: None,
            delivery_endpoint: None,
        },
        constraints: vec![],
        allowed_scope: vec![],
        forbidden_scope: vec![],
        relevant_areas: vec![],
        proof_required: vec![],
        known_unknowns: vec![],
        decision_gates: vec![],
        next_action: String::new(),
        original_request: None,
        derived_duties: vec![],
        duty_summary: None,
        delivery_endpoint: None,
    };

    apply_container_orientation_constraints(&mut packet, "dockerfile packaging");

    assert!(
        packet
            .relevant_areas
            .contains(&"architecture/CONTAINERS".to_string())
    );
    assert!(
        packet
            .constraints
            .iter()
            .any(|constraint| constraint.contains("root Dockerfile must package"))
    );
    assert!(
        packet
            .proof_required
            .iter()
            .any(|proof| proof.contains("root Dockerfile"))
    );
}

fn structured_init_proof_config() -> DecapodProjectConfig {
    let mut config = DecapodProjectConfig::default();
    config.proof.validation_buildkite_preflights = true;
    config.proof.required_profile = Some(core::readiness_profile::ProfileDeclaration {
        id: "authored.profile.v1".to_string(),
        reviewed_sources_digest: format!("sha256:{}", "0".repeat(64)),
    });
    config.proof.repository_contract = Some(core::repository_profile::RepositoryContract {
        canonical_local_target: false,
        reviewed_commands_digest: format!("sha256:{}", "1".repeat(64)),
        source_coverage: vec![core::repository_profile::SourceCoverage {
            source: ".github/workflows/consumer.yml".into(),
            commands: vec!["lint".into(), "smoke".into()],
            ci_only: false,
            reason: None,
        }],
        executions: BTreeMap::new(),
        targets: BTreeMap::new(),
        non_verification_paths: Vec::new(),
    });
    config.proof.commands = vec![
        proof::ProofDef {
            name: "lint".to_string(),
            command: "cargo".to_string(),
            args: vec!["test".to_string(), "--lib".to_string()],
            description: "Preserve the authored description".to_string(),
            required: false,
        },
        proof::ProofDef {
            name: "smoke".to_string(),
            command: "printf 'a,b=c'".to_string(),
            args: vec!["argument with spaces".to_string()],
            description: "Required smoke proof".to_string(),
            required: true,
        },
    ];
    config
}

#[test]
fn init_config_roundtrip_preserves_structured_proof_definitions() {
    let config = structured_init_proof_config();
    let init = init_with_from_config(&config, PathBuf::from("."), false, false);
    let roundtrip = config_from_init_with(&init, config.repo.clone());
    assert_eq!(
        serde_json::to_value(&roundtrip.proof).unwrap(),
        serde_json::to_value(&config.proof).unwrap(),
    );
}

#[test]
fn init_guided_default_preserves_literal_commas_and_structured_proofs() {
    let config = structured_init_proof_config();
    let mut init = init_with_from_config(&config, PathBuf::from("."), false, false);
    let unchanged_input = init.proof_commands.join(",");
    apply_init_proof_command_input(&mut init, &unchanged_input);
    let roundtrip = config_from_init_with(&init, config.repo.clone());
    assert_eq!(
        serde_json::to_value(&roundtrip.proof).unwrap(),
        serde_json::to_value(&config.proof).unwrap(),
    );
}

#[test]
fn init_guided_proof_edit_preserves_only_unchanged_definitions() {
    let config = structured_init_proof_config();
    let mut init = init_with_from_config(&config, PathBuf::from("."), false, false);
    apply_init_proof_command_input(&mut init, "lint=cargo,smoke=echo replacement");
    let updated = config_from_init_with(&init, config.repo.clone());
    assert_eq!(
        serde_json::to_value(&updated.proof.commands[0]).unwrap(),
        serde_json::to_value(&config.proof.commands[0]).unwrap(),
    );
    assert_eq!(updated.proof.commands[1].command, "echo replacement");
    assert!(updated.proof.commands[1].args.is_empty());
    assert!(updated.proof.commands[1].required);
}

#[test]
fn init_config_explicit_false_overrides_buildkite_without_removing_proofs() {
    let config = structured_init_proof_config();
    let mut init = init_with_from_config(&config, PathBuf::from("."), false, false);
    init.validation_buildkite_preflights = Some(false);
    let updated = config_from_init_with(&init, config.repo.clone());
    assert!(!updated.proof.validation_buildkite_preflights);
    assert_eq!(
        serde_json::to_value(&updated.proof.commands).unwrap(),
        serde_json::to_value(&config.proof.commands).unwrap(),
    );
}

#[test]
fn init_config_roundtrip_does_not_use_shorthand_as_structured_proof_authority() {
    let mut config = structured_init_proof_config();
    config.proof.commands[0].name = "a".to_string();
    config.proof.commands[0].command = "b=c".to_string();
    config.proof.commands[1].name = "a=b".to_string();
    config.proof.commands[1].command = "c".to_string();
    let init = init_with_from_config(&config, PathBuf::from("."), false, false);
    assert_eq!(init.proof_commands[0], init.proof_commands[1]);
    let roundtrip = config_from_init_with(&init, config.repo.clone());
    assert_eq!(
        serde_json::to_value(&roundtrip.proof).unwrap(),
        serde_json::to_value(&config.proof).unwrap(),
    );
}

#[test]
fn project_identity_inference_prefers_product_sections_over_narrow_task() {
    let tmp = tempdir().unwrap();
    let specs = tmp.path().join(".decapod/managed/specs");
    fs::create_dir_all(&specs).unwrap();
    fs::write(
        tmp.path().join("recipe.py"),
        "def scale(amount, ratio): return amount * ratio\n",
    )
    .unwrap();
    fs::write(specs.join("INTENT.md"), "# Intent\n\n## Current Task\nFix fractional servings in the parser.\n\n## Product Outcome\nRecipe Kit helps home cooks scale ingredient quantities.\n").unwrap();
    fs::write(specs.join("ARCHITECTURE.md"), "# Architecture\n\n## Recent Change\nAdjust the rounding branch.\n\n## Direction\nA Python library with a pure ingredient-scaling core.\n").unwrap();
    let ctx = infer_repo_context(tmp.path()).unwrap();
    assert_eq!(
        ctx.product_summary.as_deref(),
        Some("Recipe Kit helps home cooks scale ingredient quantities.")
    );
    assert_eq!(
        ctx.architecture_direction.as_deref(),
        Some("A Python library with a pure ingredient-scaling core.")
    );
}

#[test]
fn repository_shape_does_not_invent_product_or_runtime_guarantees() {
    let tmp = tempdir().unwrap();
    fs::create_dir(tmp.path().join("backend")).unwrap();
    fs::write(
        tmp.path().join("recipe.py"),
        "def scale(amount, ratio): return amount * ratio\n",
    )
    .unwrap();
    let ctx = infer_repo_context(tmp.path()).unwrap();
    assert_eq!(
        ctx.product_summary.as_deref(),
        Some("Define the user-visible outcome in one paragraph.")
    );
    let direction = ctx.architecture_direction.unwrap();
    assert!(direction.contains("confirm interfaces"));
    assert!(!direction.contains("durable state ownership"));
    assert!(!direction.contains("proof-gated releases"));
}

#[test]
fn unspecified_init_defaults_do_not_reset_authored_settings() {
    for subcommand in [None, Some("with"), Some("wtih")] {
        let mut args = vec!["decapod", "init"];
        if let Some(subcommand) = subcommand {
            args.push(subcommand);
        }
        args.extend(["--all", "--force", "--no-specs", "--no-ci"]);
        let matches = Cli::command().try_get_matches_from(&args).unwrap();
        let group = matches.subcommand_matches("init").unwrap();
        let options = group.subcommand_matches("with").unwrap_or(group);
        let parsed = Cli::from_arg_matches(&matches).unwrap();
        let mut config = structured_init_proof_config();
        config.repo.set_backend(cli::BackendType::Cloud);
        config.init.diagram_style = InitDiagramStyle::Mermaid;
        config.repo.external_tracker = true;
        config.tracker.provider = "beads".into();
        config.tracker.project = Some("consumer".into());
        let mut init = match parsed.command {
            Command::Init(group) => match group.command {
                Some(InitCommand::With(with)) => *with,
                _ => init_with_from_config(
                    &DecapodProjectConfig::default(),
                    PathBuf::from("."),
                    true,
                    false,
                ),
            },
            _ => unreachable!(),
        };
        preserve_unspecified_init_options(&mut init, &config, options);
        let roundtrip = config_from_init_with(&init, config.repo.clone());
        assert_eq!(roundtrip.repo.effective_backend(), cli::BackendType::Cloud);
        assert_eq!(roundtrip.init.diagram_style, InitDiagramStyle::Mermaid);
        assert_eq!(roundtrip.tracker.provider, "beads");
        assert!(roundtrip.repo.external_tracker);
        assert_eq!(
            roundtrip.proof.repository_contract,
            config.proof.repository_contract
        );
    }
}

#[test]
fn init_config_preserves_reviewed_proof_order_and_contract_digest() {
    let mut config = structured_init_proof_config();
    config.proof.commands.reverse();
    let init = init_with_from_config(&config, PathBuf::from("."), false, false);
    let roundtrip = config_from_init_with(&init, config.repo.clone());
    assert_eq!(
        serde_json::to_value(&roundtrip.proof).unwrap(),
        serde_json::to_value(&config.proof).unwrap(),
        "re-init must not reorder reviewed commands or silently invalidate their contract"
    );
}

#[test]
fn init_roundtrip_preserves_basic_shared_claim_opt_in() {
    let mut config = DecapodProjectConfig::default();
    assert!(!config.governance.allow_basic_shared_claims);
    assert!(
        !toml::to_string(&config)
            .unwrap()
            .contains("allow_basic_shared_claims")
    );
    config.governance.allow_basic_shared_claims = true;
    let init = init_with_from_config(&config, PathBuf::from("."), false, false);
    let roundtrip = config_from_init_with(&init, config.repo.clone());
    assert!(roundtrip.governance.allow_basic_shared_claims);
}

#[test]
fn confirmation_retries_invalid_input_instead_of_treating_it_as_no() {
    assert_eq!(parse_setup_confirmation("maybe", true), None);
    assert_eq!(parse_setup_confirmation("YES", false), Some(true));
    assert_eq!(parse_setup_confirmation(" no ", true), Some(false));
    assert_eq!(parse_setup_confirmation("", true), Some(true));
    assert_eq!(parse_setup_confirmation("", false), Some(false));
}

#[test]
fn selector_zero_and_out_of_range_do_not_underflow_or_select_an_approval() {
    assert_eq!(find_selector_match(&["Apply", "Cancel"], "0"), None);
    assert_eq!(find_selector_match(&["Apply", "Cancel"], "3"), None);
    assert_eq!(find_selector_match(&["Apply", "Cancel"], "2"), Some(1));
}

#[test]
fn changed_config_is_backed_up_exactly_and_noop_refresh_creates_no_backup() {
    let dir = tempdir().unwrap();
    let mut config = DecapodProjectConfig::default();
    write_project_config(dir.path(), &config, false).unwrap();
    let path = dir.path().join(".decapod/config.toml");
    let original = fs::read(&path).unwrap();
    let backups = dir.path().join(".decapod/data/config-backups");
    write_project_config(dir.path(), &config, false).unwrap();
    assert!(!backups.exists());

    config.repo.product_summary = Some("A new product purpose".into());
    write_project_config(dir.path(), &config, true).unwrap();
    assert!(!backups.exists());
    assert_eq!(fs::read(&path).unwrap(), original);

    write_project_config(dir.path(), &config, false).unwrap();
    let digest = format!("{:x}", Sha256::digest(&original));
    assert_eq!(
        fs::read(backups.join(format!("{digest}.toml"))).unwrap(),
        original
    );
    assert_eq!(fs::read_dir(&backups).unwrap().count(), 1);
    assert!(
        fs::read_to_string(path)
            .unwrap()
            .contains("A new product purpose")
    );
}

#[test]
fn review_keeps_existing_cloud_isolation_and_full_proof_settings() {
    let dir = tempdir().unwrap();
    let mut config = DecapodProjectConfig::default();
    config.repo.set_backend(BackendType::Cloud);
    config.custody.isolation = IsolationMode::Container;
    config.proof.validation_buildkite_preflights = true;
    let init = init_with_from_config(&config, dir.path().to_path_buf(), false, false);
    let rows = setup_review_rows(&config.repo, &init);
    let value = |key| {
        rows.iter()
            .find(|(label, _)| *label == key)
            .unwrap()
            .1
            .clone()
    };
    assert!(value("Storage").contains("Darkmatter"));
    assert!(value("Workspace").contains("containers"));
    assert!(value("Proof").contains("Buildkite"));
    assert!(value("Darkmatter setup").contains("service confirms repository access"));
    assert!(rows.iter().all(|(label, value)| {
        *label != "Cloud seats" && *label != "Billing" && !value.contains("USD")
    }));
    assert!(
        config_from_init_with(&init, config.repo.clone())
            .repo
            .effective_backend()
            .is_cloud()
    );
}

#[test]
fn setup_presentation_keeps_scaffold_guidance_out_of_product_defaults() {
    let dir = tempdir().unwrap();
    let repo = infer_repo_context(dir.path()).unwrap();
    assert_eq!(setup_purpose_default(repo.product_summary.as_deref()), "");
    assert_eq!(
        setup_architecture_label(repo.architecture_direction.as_deref()),
        "Discover with your agent"
    );
    // The machine-facing inference contract retains its explicit unknown marker.
    assert_eq!(
        repo.product_summary.as_deref(),
        Some(INIT_PURPOSE_PLACEHOLDER)
    );
    assert_eq!(
        setup_purpose_default(Some("Build a music studio")),
        "Build a music studio"
    );
    assert_eq!(
        setup_architecture_label(Some("event-driven workers")),
        "event-driven workers"
    );
}

#[test]
fn init_readme_badge_defaults_true_roundtrips_opt_out_and_syncs_versioned_badge() {
    let mut config = DecapodProjectConfig::default();
    assert!(config.init.readme_badge);
    config.init.readme_badge = false;
    config.governance.publication_deny_identifiers = vec!["internal.secret:prefix".into()];
    let init = init_with_from_config(&config, PathBuf::from("."), false, false);
    let roundtrip = config_from_init_with(&init, config.repo.clone());
    assert!(!roundtrip.init.readme_badge);
    assert_eq!(
        roundtrip.governance.publication_deny_identifiers,
        vec!["internal.secret:prefix".to_owned()]
    );

    let dir = tempdir().unwrap();
    let readme = dir.path().join("README.md");
    fs::write(&readme, "# sample\n\nA governed project.\n").unwrap();
    // Respect protected_paths.
    sync_readme_badge(dir.path(), &["README.md".into()], "0.162.0").unwrap();
    assert_eq!(
        fs::read_to_string(&readme).unwrap(),
        "# sample\n\nA governed project.\n"
    );

    // Insert versioned badge when enabled and unprotected.
    sync_readme_badge(dir.path(), &[], "0.162.0").unwrap();
    let first = fs::read_to_string(&readme).unwrap();
    assert!(first.contains(&decapod_readme_badge_markdown("0.162.0")));
    assert!(first.contains("A governed project."));

    // Idempotent version upgrade on re-init.
    sync_readme_badge(dir.path(), &[], "0.163.0").unwrap();
    let upgraded = fs::read_to_string(&readme).unwrap();
    assert!(upgraded.contains(&decapod_readme_badge_markdown("0.163.0")));
    assert!(!upgraded.contains("v0.162.0"));
}

#[test]
fn unavailable_policy_trust_blocks_automatic_session_issuance() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let store = root.join(".decapod/data");
    std::fs::create_dir_all(&store).unwrap();
    let agent = "session-trust-fixture";
    assert!(!is_privileged_session_identity(&store, agent).unwrap());

    let policy_db = plugins::policy::policy_db_path(&store);
    std::fs::write(&policy_db, b"unavailable policy datastore test fixture").unwrap();
    let error = auto_acquire_session_with_cache(root, agent, false).unwrap_err();
    assert!(error.to_string().contains("SESSION_TRUST_UNAVAILABLE"));
    assert!(
        session_file_candidates(root, agent)
            .iter()
            .all(|path| !path.exists())
    );
    assert_eq!(
        std::fs::read(policy_db).unwrap(),
        b"unavailable policy datastore test fixture"
    );
    assert!(is_privileged_session_identity(&store, "operator").unwrap());
}

#[test]
fn readable_uninitialized_agent_registry_allows_ordinary_bootstrap() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let store = root.join(".decapod/data");
    std::fs::create_dir_all(&store).unwrap();
    let path = plugins::policy::policy_db_path(&store);
    let connection = core::db::db_connect(path.to_str().unwrap()).unwrap();
    connection
        .execute("CREATE TABLE bootstrap_fixture (name TEXT)", [])
        .unwrap();
    assert!(!is_privileged_session_identity(&store, "ordinary").unwrap());
    assert!(is_privileged_session_identity(&store, "operator").unwrap());

    connection
        .execute(
            "CREATE VIEW agents AS SELECT name FROM bootstrap_fixture",
            [],
        )
        .unwrap();
    let error = is_privileged_session_identity(&store, "ordinary").unwrap_err();
    assert!(error.to_string().contains("SESSION_TRUST_UNAVAILABLE"));
}

#[test]
fn valid_default_session_authenticates_when_issuance_policy_is_unavailable() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let store = root.join(".decapod/data");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(
        plugins::policy::policy_db_path(&store),
        b"unavailable policy datastore test fixture",
    )
    .unwrap();
    let token = new_session_token(configured_session_backend(root));
    let password = generate_ephemeral_password().unwrap();
    let issued = now_epoch_secs();
    let record = AgentSessionRecord {
        agent_id: "unknown".to_string(),
        password_hash: hash_password(&password, &token),
        token: token.clone(),
        issued_at_epoch_secs: issued,
        expires_at_epoch_secs: issued + 300,
    };
    write_agent_session(root, &record).unwrap();
    ensure_session_valid_in_dir(root, "unknown", Some(&password), true).unwrap();
    assert_eq!(
        read_agent_session(root, "unknown").unwrap().unwrap().token,
        token
    );
    remove_agent_session_files(root, "unknown").unwrap();
}

#[test]
fn explicit_wrong_session_password_fails_closed_without_auto_acquire() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let store = root.join(".decapod/data");
    std::fs::create_dir_all(&store).unwrap();
    let agent = "peer-session-test-2681";
    let token = new_session_token(configured_session_backend(root));
    let password = generate_ephemeral_password().unwrap();
    let issued = now_epoch_secs();
    let record = AgentSessionRecord {
        agent_id: agent.to_string(),
        password_hash: hash_password(&password, &token),
        token: token.clone(),
        issued_at_epoch_secs: issued,
        expires_at_epoch_secs: issued + 300,
    };
    write_agent_session(root, &record).unwrap();

    // Explicit wrong password must fail closed even when allow_process_cache == true.
    let err =
        ensure_session_valid_in_dir(root, agent, Some("wrong-password-forged"), true).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("INVALID_SESSION") && msg.contains("AGENT_IDENTITY_FORGED"),
        "expected INVALID_SESSION + AGENT_IDENTITY_FORGED, got: {msg}"
    );
    // Original session token must remain intact (not silently overwritten).
    assert_eq!(
        read_agent_session(root, agent).unwrap().unwrap().token,
        token
    );
    // Correct password still authenticates.
    ensure_session_valid_in_dir(root, agent, Some(&password), true).unwrap();
    remove_agent_session_files(root, agent).unwrap();
}

#[test]
fn darkmatter_init_purchase_guidance_formats_human_and_agent_json_and_gates_local() {
    let url_with_repo =
        core::cloud_client::darkmatter_purchase_flow_url(Some("DecapodLabs/decapod"), None);
    assert_eq!(
        url_with_repo,
        "https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=decapod_cli&seats=1&billing=month&repo=DecapodLabs%2Fdecapod"
    );

    let rendered =
        format_darkmatter_init_purchase_guidance(&url_with_repo, Some("DecapodLabs/decapod"));
    assert!(rendered.contains("Darkmatter Pro Purchase Flow"));
    assert!(rendered.contains(&format!("Purchase URL: {url_with_repo}")));
    assert!(rendered.contains("Repository: DecapodLabs/decapod"));
    assert!(rendered.contains("Human:"));
    assert!(rendered.contains("Agent:"));
    let json_line = rendered
        .lines()
        .find_map(|line| line.strip_prefix("  Agent JSON: "))
        .expect("structured Agent JSON line");
    let parsed: serde_json::Value =
        serde_json::from_str(json_line).expect("valid purchase guidance JSON");
    assert_eq!(
        parsed["schema_version"],
        "decapod.darkmatter.purchase-flow.v1"
    );
    assert_eq!(parsed["backend"], "darkmatter");
    assert_eq!(parsed["purchase_contract"], "darkmatter_pro");
    assert_eq!(parsed["purchase_url"], url_with_repo);
    assert_eq!(parsed["repository"], "DecapodLabs/decapod");

    // Invalid repo slugs are omitted from the JSON and text output safely.
    let url_no_repo = core::cloud_client::darkmatter_purchase_flow_url(Some("../bad?x=1"), None);
    let sanitized_json = darkmatter_init_purchase_guidance_json(&url_no_repo, Some("../bad?x=1"));
    assert_eq!(sanitized_json["purchase_url"], url_no_repo);
    assert!(sanitized_json.get("repository").is_none());

    // Non-interactive mode must never trigger interactive browser handoff prompts.
    assert!(!can_prompt_interactive_browser_handoff(false));

    // Local and state setup review rows must remain 100% free of Darkmatter purchase URLs.
    let dir = tempdir().unwrap();
    for backend in [BackendType::Local, BackendType::State] {
        let mut config = DecapodProjectConfig::default();
        config.repo.set_backend(backend);
        let init = init_with_from_config(&config, dir.path().to_path_buf(), false, false);
        let rows = setup_review_rows(&config.repo, &init);
        assert!(
            rows.iter()
                .all(|(_, value)| !value.contains("purchase_contract=darkmatter_pro")),
            "backend {backend:?} must not emit Darkmatter purchase URL"
        );
    }

    // Cloud setup review rows surface the exact canonical purchase flow URL while keeping
    // the Darkmatter setup guidance intact.
    let mut cloud_cfg = DecapodProjectConfig::default();
    cloud_cfg.repo.set_backend(BackendType::Cloud);
    let cloud_init = init_with_from_config(&cloud_cfg, dir.path().to_path_buf(), false, false);
    let cloud_rows = setup_review_rows(&cloud_cfg.repo, &cloud_init);
    let setup_row = cloud_rows
        .iter()
        .find(|(label, _)| *label == "Darkmatter setup")
        .expect("Darkmatter setup row");
    assert!(setup_row.1.contains("service confirms repository access"));
    let purchase_row = cloud_rows
        .iter()
        .find(|(label, _)| *label == "Purchase URL")
        .expect("Purchase URL row");
    assert_eq!(
        purchase_row.1,
        "https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=decapod_cli&seats=1&billing=month"
    );
}
