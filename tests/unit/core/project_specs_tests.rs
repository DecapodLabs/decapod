// Moved from src/decapod/core/project_specs.rs
use super::*;

#[test]
fn config_materiality_parses_documents_and_names_the_changed_section() {
    let base = "schema_version = \"1.0.0\"\n[proof]\nmode = \"old\"\n";
    let updated = "schema_version = \"1.0.0\"\n[proof]\nmode = \"new\"\n";
    assert!(config_contract_changes(Some(base), Some(base)).is_empty());
    assert_eq!(
        config_contract_changes(Some(base), Some(updated)),
        vec!["[proof]".to_string()]
    );
    assert_eq!(
        config_contract_changes(Some(base), Some("[proof\n")),
        vec![".decapod/config.toml unparseable".to_string()]
    );
}

#[test]
fn first_markdown_content_line_uses_bullet_text_before_code_fence() {
    let markdown = r#"# Intent

## Product Outcome
- Decapod governs agent work.

## Product View
```mermaid
flowchart LR
```
"#;

    assert_eq!(
        first_markdown_content_line(markdown).as_deref(),
        Some("Decapod governs agent work.")
    );
}

#[test]
fn first_markdown_content_line_ignores_html_and_fenced_blocks() {
    let markdown = r#"<p align="center">ignored</p>

```bash
cargo install decapod
```

Real product summary.
"#;

    assert_eq!(
        first_markdown_content_line(markdown).as_deref(),
        Some("Real product summary.")
    );
}

#[test]
fn repo_signal_fingerprint_changes_when_source_changes() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("main.rs"), "fn main() {}\n").unwrap();
    let before = repo_signal_fingerprint(dir.path()).unwrap();
    fs::write(
        src.join("main.rs"),
        "fn main() { println!(\"changed\"); }\n",
    )
    .unwrap();
    let after = repo_signal_fingerprint(dir.path()).unwrap();
    assert_ne!(before, after);
}

#[test]
fn config_hash_input_normalizes_line_endings() {
    let unix = "[repo]\nname = \"decapod\"\n";
    let windows = "[repo]\r\nname = \"decapod\"\r\n";

    assert_eq!(
        normalize_text_for_hash(unix),
        normalize_text_for_hash(windows)
    );
}

#[test]
fn config_hash_tracks_both_project_authority_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let decapod = dir.path().join(".decapod");
    fs::create_dir_all(&decapod).unwrap();
    fs::write(decapod.join("config.toml"), "[repo]\nname = \"decapod\"\n").unwrap();
    fs::write(decapod.join("OVERRIDE.md"), "# override\n").unwrap();

    let before = config_input_hash(dir.path()).unwrap();
    fs::write(decapod.join("OVERRIDE.md"), "# changed override\n").unwrap();
    let after_override = config_input_hash(dir.path()).unwrap();
    assert_ne!(before, after_override);

    fs::write(
        decapod.join("config.toml"),
        "[repo]\nname = \"different\"\n",
    )
    .unwrap();
    let after_config = config_input_hash(dir.path()).unwrap();
    assert_ne!(after_override, after_config);
}

#[test]
fn codebase_attestation_preserves_authored_spec_content() {
    let body = "# Intent\n\nAuthored product contract.\n";
    let updated = update_codebase_attestation(body, "abc123", "`src/` (2 files)");
    assert!(updated.contains("Authored product contract."));
    assert!(updated.contains("Repository signal fingerprint: `abc123`"));
}

#[test]
fn refresh_preserves_proof_surfaces_and_other_authored_sections_twice() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOCAL_PROJECT_SPECS_VALIDATION);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let authored = "# Validation\n\n## Proof Surfaces\n\n- Verify the project-specific doc contract.\n\n## Verification Method\n\nKeep dated evidence and exact commands.\n\n## Participant Promotion Proof\n\nEvidence from the project owner.\n";
    fs::write(&path, authored).unwrap();
    let capabilities = vec!["persistent-state".to_string(), "public-api".to_string()];
    refresh_specs_from_codebase(dir.path(), &capabilities).unwrap();
    let first = fs::read_to_string(&path).unwrap();
    assert!(first.contains(authored.trim_end()));
    refresh_specs_from_codebase(dir.path(), &capabilities).unwrap();
    assert_eq!(first, fs::read_to_string(&path).unwrap());
}

#[test]
fn refresh_refuses_generated_ranges_that_swallow_proof_surfaces_before_any_write() {
    let dir = tempfile::tempdir().unwrap();
    let intent_path = dir.path().join(LOCAL_PROJECT_SPECS_INTENT);
    let validation_path = dir.path().join(LOCAL_PROJECT_SPECS_VALIDATION);
    fs::create_dir_all(intent_path.parent().unwrap()).unwrap();
    fs::write(&intent_path, "# Intent\n\nPreserve this too.\n").unwrap();
    let malformed = "# Validation\n\n<!-- decapod:capability-overlay:persistent-state:start -->\n## Proof Surfaces\n\n- Project-specific authored obligation.\n<!-- decapod:capability-overlay:persistent-state:end -->\n\n## Promotion Gates\n\nKeep these gates.\n";
    fs::write(&validation_path, malformed).unwrap();
    let error = refresh_specs_from_codebase(dir.path(), &[])
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("SPEC_REFRESH_AUTHORED_CONTENT_LOSS"),
        "{error}"
    );
    assert!(error.contains("VALIDATION.md"), "{error}");
    assert_eq!(fs::read_to_string(&validation_path).unwrap(), malformed);
    assert_eq!(
        fs::read_to_string(&intent_path).unwrap(),
        "# Intent\n\nPreserve this too.\n"
    );
    assert!(!dir.path().join(LOCAL_PROJECT_SPECS_MANIFEST).exists());
}

#[test]
fn refresh_preserves_bullets_adjacent_to_inline_and_consecutive_generated_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LOCAL_PROJECT_SPECS_VALIDATION);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let body = "# Validation\n\n## Proof Surfaces\n- Authored before.<!-- decapod:capability-overlay:public-api:start -->\nGenerated API obligations.\n<!-- decapod:capability-overlay:public-api:end --> Authored after.\n<!-- decapod:capability-overlay:persistent-state:start -->\nGenerated storage obligations.\n<!-- decapod:capability-overlay:persistent-state:end -->\n\n## Promotion Gates\nKeep the gate.\n";
    fs::write(&path, body).unwrap();
    for _ in 0..2 {
        refresh_specs_from_codebase(dir.path(), &[]).unwrap();
        let updated = fs::read_to_string(&path).unwrap();
        assert!(updated.contains("- Authored before."));
        assert!(updated.contains("Authored after."));
        assert!(updated.contains("Keep the gate."));
    }
}

#[test]
fn codebase_attestation_refresh_collapses_legacy_duplicates() {
    let body = "# Validation\n\nAuthored guidance.\n\n\
## Codebase Attestation\n\n\
- Repository signal fingerprint: `old-one`\n\
- Significant implementation surfaces: `src/` (1 files)\n\
- Refreshed from the current codebase by `decapod specs.refresh`\n\
<!-- decapod:codebase-attestation:end -->\n\n\
<!-- decapod:codebase-attestation:start -->\n\
## Codebase Attestation\n\n\
- Repository signal fingerprint: `old-two`\n\
- Significant implementation surfaces: `src/` (1 files)\n\
- Refreshed from the current codebase by `decapod specs.refresh`\n\
<!-- decapod:codebase-attestation:end -->\n\n\
## Bounded Execution\n\nKeep this authored section.\n";

    let updated = update_codebase_attestation(body, "new-fingerprint", "`src/` (2 files)");
    assert_eq!(
        updated.matches(CODEBASE_ATTESTATION_START).count(),
        1,
        "refresh must leave one attestation start marker"
    );
    assert_eq!(
        updated.matches(CODEBASE_ATTESTATION_END).count(),
        1,
        "refresh must leave one attestation end marker"
    );
    assert_eq!(updated.matches("## Codebase Attestation").count(), 1);
    assert!(updated.contains("Authored guidance."));
    assert!(updated.contains("## Bounded Execution"));
    assert!(updated.contains("new-fingerprint"));
    assert!(!updated.contains("old-one"));
    assert!(!updated.contains("old-two"));
    assert_eq!(
        updated,
        update_codebase_attestation(&updated, "new-fingerprint", "`src/` (2 files)"),
        "repeated refresh must be byte-stable"
    );
}

#[test]
fn normalize_markdown_heading_boundaries_repairs_compacted_specs() {
    let compacted = "# Validation## Validation Philosophy\ntext.## Validation Harness\n## Idempotency Contracts| Operation | Key ||---|---|| create | id |\n## Checklist- [ ] verify\n### Nested Heading\n```text\n## keep inline\n```## Invariants\n";
    let normalized = normalize_markdown_heading_boundaries(compacted);

    assert_eq!(
        normalized,
        "# Validation\n\n## Validation Philosophy\ntext.\n\n## Validation Harness\n\n## Idempotency Contracts\n\n| Operation | Key |\n|---|---|\n| create | id |\n\n## Checklist\n\n- [ ] verify\n### Nested Heading\n```text\n## keep inline\n```\n\n## Invariants\n"
    );
}

#[test]
fn mermaid_syntax_errors_guard_generated_diagrams() {
    let valid = "```mermaid\nflowchart LR\n  A[Intent] --> B[Proof]\n```\n";
    assert!(mermaid_syntax_errors(valid).is_empty());

    let invalid = "```mermaid\nflowchart LR\n  A[Intent --> B[Proof]\n";
    let errors = mermaid_syntax_errors(invalid);
    assert!(
        errors
            .iter()
            .any(|error| error.contains("unclosed Mermaid fence"))
    );
}

#[test]
fn material_spec_body_ignores_fingerprint_and_capability_blocks() {
    let authored = "# Intent\n\n## Product Outcome\n- Ship governed agent workflows.\n";
    let with_generated = format!(
        "{authored}\n\
         <!-- decapod:declared-capabilities:start -->\n\
         ## Declared Capability Surfaces\n\
         - `control-plane`\n\
         <!-- decapod:declared-capabilities:end -->\n\
         <!-- decapod:capability-overlay:public-api:start -->\n\
         ## Public API Overlay\n\
         - versioned contracts\n\
         <!-- decapod:capability-overlay:public-api:end -->\n\
         <!-- decapod:codebase-attestation:start -->\n\
         ## Codebase Attestation\n\
         - Repository signal fingerprint: `oldfp`\n\
         <!-- decapod:codebase-attestation:end -->\n"
    );
    let fingerprint_only = with_generated.replace("`oldfp`", "`newfp`");

    assert_eq!(
        material_spec_body(&with_generated).trim(),
        authored.trim(),
        "generated blocks must not contribute material prose"
    );
    assert!(
        !material_spec_bodies_differ(&with_generated, &fingerprint_only),
        "fingerprint-only attestation refresh is not a material rewrite"
    );

    let rewritten = format!(
        "{}\n## Change Log\n- Require material living-spec rewrites beyond fingerprints (#1183).\n{}",
        authored,
        "<!-- decapod:codebase-attestation:start -->\n## Codebase Attestation\n- Repository signal fingerprint: `newfp`\n<!-- decapod:codebase-attestation:end -->\n"
    );
    assert!(
        material_spec_bodies_differ(&with_generated, &rewritten),
        "authored prose changes must count as material"
    );
}

#[test]
fn material_specs_change_vs_base_detects_fingerprint_only_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(root)
        .status()
        .unwrap();
    std::process::Command::new("git")
        .args(["config", "user.email", "test@test.com"])
        .current_dir(root)
        .status()
        .unwrap();
    std::process::Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(root)
        .status()
        .unwrap();

    let specs = root.join(".decapod/managed/specs");
    fs::create_dir_all(&specs).unwrap();
    let intent = specs.join("INTENT.md");
    let base_body = "# Intent\n\nAuthored contract.\n\n<!-- decapod:codebase-attestation:start -->\n## Codebase Attestation\n- Repository signal fingerprint: `aaa`\n<!-- decapod:codebase-attestation:end -->\n";
    fs::write(&intent, base_body).unwrap();
    // Seed remaining living specs so the report covers the full set.
    for name in [
        "README.md",
        "ARCHITECTURE.md",
        "INTERFACES.md",
        "VALIDATION.md",
        "SEMANTICS.md",
        "OPERATIONS.md",
        "SECURITY.md",
    ] {
        fs::write(specs.join(name), format!("# {name}\n\nBaseline.\n")).unwrap();
    }
    std::process::Command::new("git")
        .args(["add", "."])
        .current_dir(root)
        .status()
        .unwrap();
    std::process::Command::new("git")
        .args(["commit", "-m", "base"])
        .current_dir(root)
        .status()
        .unwrap();
    std::process::Command::new("git")
        .args(["checkout", "-q", "-b", "feature"])
        .current_dir(root)
        .status()
        .unwrap();

    // Default branch after git init may be master or main depending on config.
    let base = if std::process::Command::new("git")
        .args(["rev-parse", "--verify", "master"])
        .current_dir(root)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        "master"
    } else {
        "main"
    };

    let fingerprint_only = base_body.replace("`aaa`", "`bbb`");
    fs::write(&intent, fingerprint_only).unwrap();
    let report = material_specs_change_vs_base(root, base).expect("report");
    assert!(
        !report.has_material_change,
        "fingerprint-only refresh must not pass material gate: {report:?}"
    );
    assert!(
        report
            .fingerprint_only_changed_paths
            .iter()
            .any(|p| p.ends_with("INTENT.md")),
        "{report:?}"
    );

    fs::write(
        &intent,
        "# Intent\n\nAuthored contract plus material rewrite for #1183.\n\n<!-- decapod:codebase-attestation:start -->\n## Codebase Attestation\n- Repository signal fingerprint: `bbb`\n<!-- decapod:codebase-attestation:end -->\n",
    )
    .unwrap();
    let report = material_specs_change_vs_base(root, base).expect("report after rewrite");
    assert!(report.has_material_change, "{report:?}");
    assert!(
        report
            .material_changed_paths
            .iter()
            .any(|p| p.ends_with("INTENT.md")),
        "{report:?}"
    );
}

#[test]
fn legacy_manifest_without_capability_provenance_is_readable() {
    let legacy = r#"{
          "schema_version": "1.0.0",
          "template_version": "scaffold-v3",
          "generated_at": "1Z",
          "repo_signal_fingerprint": "abc",
          "files": []
        }"#;
    let parsed: ProjectSpecsManifest = serde_json::from_str(legacy).unwrap();
    assert!(parsed.declared_capabilities.is_empty());
    assert!(parsed.capability_definition_version.is_empty());
}

#[test]
fn codebase_attestation_names_the_executable_refresh_surface() {
    let updated = update_codebase_attestation("# Intent\nAuthored purpose.\n", "proof", "src/");
    assert!(updated.contains("by `decapod rpc --op specs.refresh`"));
    assert!(!updated.contains("by `decapod specs.refresh`"));
    assert!(updated.contains("Authored purpose."));
}

#[test]
fn project_summaries_skip_task_preambles_generated_blocks_and_fenced_headings() {
    let intent = "# Intent\n\n<!-- decapod:declared-capabilities:start -->\n## Declared Capability Surfaces\n- background-processing\n<!-- decapod:declared-capabilities:end -->\n\n## Current Task\nFix fractional servings.\n\n```markdown\n## Product Outcome\nThis is only an example.\n```\n\n## Product Outcome\nRecipe Kit helps home cooks scale ingredient quantities.\n";
    assert_eq!(
        project_purpose_summary(intent).as_deref(),
        Some("Recipe Kit helps home cooks scale ingredient quantities.")
    );
    let architecture = "# Architecture\n\n## Current Task\nFix fractional servings.\n\n## Direction\nA pure Python scaling core exposed as a library.\n";
    assert_eq!(
        project_architecture_summary(architecture).as_deref(),
        Some("A pure Python scaling core exposed as a library.")
    );
    assert!(project_purpose_summary("# Intent\n\nUnscoped legacy prose.\n").is_none());
    assert!(project_purpose_summary("<!-- decapod:declared-capabilities:start -->\n- background-processing\n<!-- decapod:declared-capabilities:end -->").is_none());
}

#[test]
fn project_context_prefers_configured_identity_and_leaves_legacy_scope_unknown() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(LOCAL_PROJECT_SPECS_DIR)).unwrap();
    fs::write(
        dir.path().join(LOCAL_PROJECT_SPECS_INTENT),
        "# Intent\n\nFix one rounding branch.\n",
    )
    .unwrap();
    fs::write(
        dir.path().join(LOCAL_PROJECT_SPECS_ARCHITECTURE),
        "# Architecture\n\nAdjust the import parser.\n",
    )
    .unwrap();
    let unknown = local_project_specs_context(dir.path());
    assert!(unknown.intent.is_none());
    assert!(unknown.architecture.is_none());
    assert!(
        unknown
            .update_guidance
            .contains("leave project identity unknown")
    );
    let mut config = crate::cli::DecapodProjectConfig::default();
    config.repo.product_summary = Some("Recipe Kit scales ingredient quantities.".to_string());
    config.repo.architecture_direction = Some("A pure Python library.".to_string());
    fs::write(
        dir.path().join(".decapod/config.toml"),
        toml::to_string(&config).expect("serialize complete project config fixture"),
    )
    .unwrap();
    crate::cli::DecapodProjectConfig::load(dir.path())
        .expect("configured identity fixture must satisfy the project config schema");
    let configured = local_project_specs_context(dir.path());
    assert_eq!(
        configured.intent.as_deref(),
        Some("Recipe Kit scales ingredient quantities.")
    );
    assert_eq!(
        configured.architecture.as_deref(),
        Some("A pure Python library.")
    );
}

#[test]
fn nested_task_headings_cannot_establish_project_identity() {
    let body = "# Intent\n\n## Current Task\n### Overview\nFix parser rounding.\n### Direction\nEdit the parser.\n";
    assert!(project_purpose_summary(body).is_none());
    assert!(project_architecture_summary(body).is_none());
}

#[test]
fn purpose_first_specs_keep_distinct_domain_context() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(LOCAL_PROJECT_SPECS_DIR)).unwrap();
    for (path, section, summary) in [
        (
            LOCAL_PROJECT_SPECS_INTERFACES,
            "Contract Overview",
            "The scaling API accepts quantities and a serving ratio.",
        ),
        (
            LOCAL_PROJECT_SPECS_VALIDATION,
            "Validation Strategy",
            "Golden recipes and fractional-serving tests exercise scaling.",
        ),
        (
            LOCAL_PROJECT_SPECS_SEMANTICS,
            "Semantics Overview",
            "Scaling preserves ingredient order and unit labels.",
        ),
        (
            LOCAL_PROJECT_SPECS_OPERATIONS,
            "Deployment Model",
            "The library runs inside its caller's Python process.",
        ),
        (
            LOCAL_PROJECT_SPECS_SECURITY,
            "Threat Model",
            "Untrusted text enters through the recipe import boundary.",
        ),
    ] {
        fs::write(dir.path().join(path), format!("# Spec\n\n## Project Purpose\nRecipe Kit scales ingredients.\n\n## {section}\n{summary}\n")).unwrap();
    }
    let ctx = local_project_specs_context(dir.path());
    assert_eq!(
        ctx.interfaces.as_deref(),
        Some("The scaling API accepts quantities and a serving ratio.")
    );
    assert_eq!(
        ctx.validation.as_deref(),
        Some("Golden recipes and fractional-serving tests exercise scaling.")
    );
    assert_eq!(
        ctx.semantics.as_deref(),
        Some("Scaling preserves ingredient order and unit labels.")
    );
    assert_eq!(
        ctx.operations.as_deref(),
        Some("The library runs inside its caller's Python process.")
    );
    assert_eq!(
        ctx.security.as_deref(),
        Some("Untrusted text enters through the recipe import boundary.")
    );
}

#[test]
fn readme_identity_uses_product_section_or_intro_never_task_section_fallback() {
    let scoped = "# Recipe Kit\n\n## Current Task\nFix parser rounding.\n\n## Introduction\nRecipe Kit scales ingredients.\n";
    assert_eq!(
        readme_project_summary(scoped).as_deref(),
        Some("Recipe Kit scales ingredients.")
    );
    assert!(
        readme_project_summary("# Recipe Kit\n\n## Current Task\nFix parser rounding.\n").is_none()
    );
    assert_eq!(readme_project_summary("# Recipe Kit\n\nRecipe Kit scales ingredients.\n\n## Current Task\nFix parser rounding.\n").as_deref(), Some("Recipe Kit scales ingredients."));
}

#[test]
fn managed_specs_and_generated_spec_context_exclude_maintainer_entrypoint_drift_setting() {
    const FORBIDDEN_KEY: &str = "_allow_entrypoint_version_drift";

    // Check fresh scaffolded living specs and generated context
    let dir = tempfile::tempdir().unwrap();
    let specs_dir = dir.path().join(".decapod/managed/specs");
    fs::create_dir_all(&specs_dir).unwrap();
    for spec in LOCAL_PROJECT_SPECS {
        if let Some(rendered) = crate::core::scaffold::render_project_spec_content(
            spec.path,
            crate::core::scaffold::DiagramStyle::Mermaid,
            None,
        ) {
            assert!(
                !rendered.contains(FORBIDDEN_KEY),
                "spec template {} must not expose {FORBIDDEN_KEY}",
                spec.path
            );
            fs::write(dir.path().join(spec.path), rendered).unwrap();
        }
    }
    let ctx = local_project_specs_context(dir.path());
    let serialized = format!("{ctx:?}");
    assert!(
        !serialized.contains(FORBIDDEN_KEY),
        "generated local_project_specs_context must not expose {FORBIDDEN_KEY}"
    );

    // Check repository-managed specs (including release-alignment guidance in OPERATIONS.md)
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_specs = repo_root.join(".decapod/managed/specs");
    if repo_specs.is_dir() {
        for spec in LOCAL_PROJECT_SPECS {
            let path = repo_root.join(spec.path);
            if path.is_file() {
                let text = fs::read_to_string(&path).unwrap();
                assert!(
                    !text.contains(FORBIDDEN_KEY),
                    "agent-facing managed spec {} must not expose maintainer-only {FORBIDDEN_KEY}",
                    spec.path
                );
            }
        }
        let ops_path = repo_root.join(LOCAL_PROJECT_SPECS_OPERATIONS);
        if ops_path.is_file() {
            let ops = fs::read_to_string(&ops_path).unwrap();
            assert!(
                ops.contains("### Current Release Alignment"),
                "OPERATIONS.md must preserve release-alignment guidance boundary"
            );
            assert!(
                !ops.contains(FORBIDDEN_KEY),
                "OPERATIONS.md release-alignment guidance must not expose {FORBIDDEN_KEY}"
            );
        }
        let repo_ctx = local_project_specs_context(repo_root);
        let repo_ctx_json = format!("{repo_ctx:?}");
        assert!(
            !repo_ctx_json.contains(FORBIDDEN_KEY),
            "repo local_project_specs_context must not expose {FORBIDDEN_KEY}"
        );
    }
}

#[test]
fn manifest_reads_legacy_fallback_and_refresh_migrates_to_managed_root() {
    let dir = tempfile::tempdir().unwrap();
    let legacy_path = dir.path().join(LEGACY_PROJECT_SPECS_MANIFEST);
    let canonical_path = dir.path().join(LOCAL_PROJECT_SPECS_MANIFEST);
    fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
    fs::write(
        dir.path().join(LOCAL_PROJECT_SPECS_INTENT),
        "# Intent\n\nAuthored purpose.\n",
    )
    .unwrap();
    fs::write(
        &legacy_path,
        serde_json::json!({
            "schema_version": LOCAL_PROJECT_SPECS_MANIFEST_SCHEMA,
            "template_version": "legacy-v1",
            "generated_at": "1700000000Z",
            "repo_signal_fingerprint": "a".repeat(64),
            "files": []
        })
        .to_string(),
    )
    .unwrap();

    // Backward-compatible read falls back to legacy `.decapod/managed/specs/.manifest.json`.
    let loaded = read_specs_manifest(dir.path())
        .unwrap()
        .expect("legacy manifest");
    assert_eq!(loaded.template_version, "legacy-v1");
    assert_eq!(
        resolve_specs_manifest_path(dir.path()).as_deref(),
        Some(legacy_path.as_path())
    );

    // Refresh writes canonical `.decapod/managed/.manifest.json` and removes legacy file (#1079).
    let refreshed = refresh_specs_manifest(dir.path(), &[]).unwrap();
    assert_eq!(refreshed.template_version, "legacy-v1");
    assert!(canonical_path.is_file());
    assert!(!legacy_path.exists());
    assert_eq!(
        resolve_specs_manifest_path(dir.path()).as_deref(),
        Some(canonical_path.as_path())
    );
}

#[test]
fn specs_refresh_bumps_bounded_codebase_contract_content_while_preserving_authored_prose() {
    let dir = tempfile::tempdir().unwrap();
    let arch_path = dir.path().join(LOCAL_PROJECT_SPECS_ARCHITECTURE);
    let iface_path = dir.path().join(LOCAL_PROJECT_SPECS_INTERFACES);
    fs::create_dir_all(arch_path.parent().unwrap()).unwrap();
    fs::create_dir_all(dir.path().join("src/decapod/core")).unwrap();
    fs::write(
        dir.path().join("src/decapod/core/alpha.rs"),
        "pub fn alpha() {}\n",
    )
    .unwrap();
    fs::write(dir.path().join("src/decapod/cli.rs"), "pub struct Cli;\n").unwrap();

    let authored_arch = "# Architecture\n\nAuthored architectural invariants.\n";
    let authored_iface = "# Interfaces\n\nAuthored interface contract.\n";
    fs::write(&arch_path, authored_arch).unwrap();
    fs::write(&iface_path, authored_iface).unwrap();

    refresh_specs_from_codebase(dir.path(), &[]).unwrap();
    let arch_v1 = fs::read_to_string(&arch_path).unwrap();
    let iface_v1 = fs::read_to_string(&iface_path).unwrap();
    assert!(arch_v1.contains("Authored architectural invariants."));
    assert!(arch_v1.contains("<!-- decapod:codebase-contract:start -->"));
    assert!(arch_v1.contains("`alpha`"));
    assert!(iface_v1.contains("`src/decapod/cli.rs`"));
    // Material body still equals authored prose (generated contract block cannot spoof #1183).
    assert!(!material_spec_bodies_differ(authored_arch, &arch_v1));

    // Adding a new core module and RPC surface bumps the spec contents deterministically (#1122).
    fs::write(
        dir.path().join("src/decapod/core/beta.rs"),
        "pub fn beta() {}\n",
    )
    .unwrap();
    fs::write(dir.path().join("src/decapod/rpc.rs"), "pub struct Rpc;\n").unwrap();

    refresh_specs_from_codebase(dir.path(), &[]).unwrap();
    let arch_v2 = fs::read_to_string(&arch_path).unwrap();
    let iface_v2 = fs::read_to_string(&iface_path).unwrap();
    assert_ne!(arch_v1, arch_v2);
    assert_ne!(iface_v1, iface_v2);
    assert!(arch_v2.contains("`beta`"));
    assert!(iface_v2.contains("`src/decapod/rpc.rs`"));
    assert!(arch_v2.contains("Authored architectural invariants."));
    assert!(iface_v2.contains("Authored interface contract."));

    // Idempotent second refresh produces zero diff.
    refresh_specs_from_codebase(dir.path(), &[]).unwrap();
    assert_eq!(arch_v2, fs::read_to_string(&arch_path).unwrap());
    assert_eq!(iface_v2, fs::read_to_string(&iface_path).unwrap());
}

#[test]
fn repo_signal_fingerprint_and_spec_input_hash_are_deterministic_across_worktree_and_untracked_files()
 {
    use std::process::Command;

    fn run_git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(dir)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .args(args)
            .output()
            .expect("git command should execute");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let sandbox = tempfile::tempdir().unwrap();
    let main_repo = sandbox.path().join("main-clone");
    let worktree_dir = main_repo.join(".decapod/workspaces/wt-branch");
    fs::create_dir_all(main_repo.join("src")).unwrap();
    fs::create_dir_all(main_repo.join(".decapod/managed/specs")).unwrap();
    fs::create_dir_all(main_repo.join(".decapod/workspaces")).unwrap();

    fs::write(main_repo.join(".gitignore"), "build/\ndist/\n*.tmp.rs\n").unwrap();
    fs::write(
        main_repo.join("Cargo.toml"),
        "[package]\nname = \"determinism\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        main_repo.join("src/lib.rs"),
        "pub fn stable() -> u8 { 1 }\n",
    )
    .unwrap();
    fs::write(
        main_repo.join(".decapod/config.toml"),
        "schema_version = \"1.0.0\"\n[repo]\nproduct_name = \"determinism\"\n",
    )
    .unwrap();
    fs::write(
        main_repo.join(LOCAL_PROJECT_SPECS_ARCHITECTURE),
        "# Architecture\n\nStable authored architecture prose.\n",
    )
    .unwrap();

    run_git(&main_repo, &["init", "-b", "main"]);
    run_git(&main_repo, &["config", "user.name", "Determinism Test"]);
    run_git(
        &main_repo,
        &["config", "user.email", "determinism@example.com"],
    );
    run_git(&main_repo, &["add", "-A"]);
    run_git(&main_repo, &["commit", "-m", "initial"]);
    // Create a standalone normal clone on a non-protected branch (mirroring CI)
    // and a linked worktree at the exact same commit (mirroring local macOS worktree).
    let normal_clone = sandbox.path().join("normal-clone");
    run_git(
        sandbox.path(),
        &[
            "clone",
            main_repo.to_str().unwrap(),
            normal_clone.to_str().unwrap(),
        ],
    );
    run_git(&normal_clone, &["checkout", "-b", "ci-branch"]);
    run_git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-b",
            "wt-branch",
            worktree_dir.to_str().unwrap(),
            "HEAD",
        ],
    );

    // Normal clone has `.git` as a directory, while linked worktree has `.git` as a regular file.
    assert!(normal_clone.join(".git").is_dir());
    assert!(worktree_dir.join(".git").is_file());

    // Plant gitignored build/output implementation-looking files in both checkouts.
    fs::create_dir_all(worktree_dir.join("build")).unwrap();
    fs::create_dir_all(worktree_dir.join("dist")).unwrap();
    fs::write(
        worktree_dir.join("build/generated.ts"),
        "export const x = 1;\n",
    )
    .unwrap();
    fs::write(worktree_dir.join("dist/bundle.js"), "console.log(1);\n").unwrap();
    fs::write(normal_clone.join("scratch.tmp.rs"), "fn ignored() {}\n").unwrap();

    let fp_clone = repo_signal_fingerprint(&normal_clone).unwrap();
    let fp_wt = repo_signal_fingerprint(&worktree_dir).unwrap();
    assert_eq!(
        fp_clone, fp_wt,
        "repo_signal_fingerprint must match across normal clone and linked worktree regardless of untracked/ignored files"
    );
    assert_eq!(
        codebase_surface_summary(&normal_clone).unwrap(),
        codebase_surface_summary(&worktree_dir).unwrap(),
        "codebase_surface_summary must match across normal clone and linked worktree regardless of untracked/ignored files"
    );
    assert_eq!(
        spec_input_hash(&normal_clone).unwrap(),
        spec_input_hash(&worktree_dir).unwrap(),
        "spec_input_hash must match across normal clone and linked worktree"
    );

    // Refresh living specs in the linked worktree and verify manifest binds the exact same fingerprint.
    let manifest_wt = refresh_specs_from_codebase(&worktree_dir, &[]).unwrap();
    assert_eq!(manifest_wt.repo_signal_fingerprint, fp_clone);
    assert_eq!(
        manifest_wt.spec_input_hash,
        spec_input_hash(&worktree_dir).unwrap()
    );

    // CRLF vs LF line endings in a living spec must still produce an identical spec_input_hash.
    let arch_wt = worktree_dir.join(LOCAL_PROJECT_SPECS_ARCHITECTURE);
    let lf_body = fs::read_to_string(&arch_wt).unwrap();
    let expected_spec_hash = spec_input_hash(&worktree_dir).unwrap();
    fs::write(&arch_wt, lf_body.replace('\n', "\r\n")).unwrap();
    assert_eq!(
        expected_spec_hash,
        spec_input_hash(&worktree_dir).unwrap(),
        "spec_input_hash must normalize CRLF/LF line endings"
    );
}

fn run_git_checked(root: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn diff_fingerprint_matches_worktree_and_head_and_ignores_governance_meta() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    run_git_checked(root, &["init", "-b", "master"]);
    run_git_checked(root, &["config", "user.email", "test@example.com"]);
    run_git_checked(root, &["config", "user.name", "Test"]);

    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn v() -> u32 { 1 }\n").unwrap();
    run_git_checked(root, &["add", "."]);
    run_git_checked(root, &["commit", "-m", "base"]);
    let base = run_git_checked(root, &["rev-parse", "HEAD"]);

    run_git_checked(root, &["checkout", "-b", "feature"]);
    fs::write(root.join("src/lib.rs"), "pub fn v() -> u32 { 2 }\n").unwrap();
    run_git_checked(root, &["add", "src/lib.rs"]);
    run_git_checked(root, &["commit", "-m", "feat"]);

    let fp_worktree = compute_diff_fingerprint(root, &base, None).unwrap();
    let fp_head = compute_diff_fingerprint(root, &base, Some("HEAD")).unwrap();
    assert_eq!(
        fp_worktree, fp_head,
        "clean working tree and HEAD must produce identical diff fingerprints"
    );

    // Mutating self-referential governance/spec metadata must not perturb diff fingerprint.
    fs::create_dir_all(root.join(".decapod/managed/specs")).unwrap();
    fs::write(root.join(".decapod/governance.json"), "{\"plan\":{}}\n").unwrap();
    fs::write(root.join(LOCAL_PROJECT_SPECS_MANIFEST), "{\"v\":1}\n").unwrap();
    fs::write(root.join(".decapod/managed/governance-document.lock"), "").unwrap();
    fs::write(
        root.join(LOCAL_PROJECT_SPECS_ARCHITECTURE),
        "# Architecture\nUpdated prose\n",
    )
    .unwrap();

    let fp_after_meta = compute_diff_fingerprint(root, &base, None).unwrap();
    assert_eq!(
        fp_head, fp_after_meta,
        "governance.json, manifest, lockfile, and spec prose must not alter diff fingerprint"
    );
}

#[test]
fn stale_spec_review_diagnostic_reports_base_ref_and_head_ref() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    run_git_checked(root, &["init", "-b", "master"]);
    run_git_checked(root, &["config", "user.email", "test@example.com"]);
    run_git_checked(root, &["config", "user.name", "Test"]);

    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/lib.rs"), "pub fn v() -> u32 { 1 }\n").unwrap();
    fs::create_dir_all(root.join(LOCAL_PROJECT_SPECS_DIR)).unwrap();
    for spec_path in crate::plan_governance::PUBLICATION_REVIEW_SPECS {
        fs::write(
            root.join(spec_path),
            format!("# Spec {spec_path}\n\nInitial authored prose.\n"),
        )
        .unwrap();
    }
    run_git_checked(root, &["add", "."]);
    run_git_checked(root, &["commit", "-m", "base"]);
    let base = run_git_checked(root, &["rev-parse", "HEAD"]);

    run_git_checked(root, &["checkout", "-b", "feature"]);
    fs::write(root.join("src/lib.rs"), "pub fn v() -> u32 { 2 }\n").unwrap();

    // Initialize plan and record a spec review with a deliberately stale diff fingerprint.
    crate::plan_governance::init_plan(
        root,
        crate::plan_governance::InitPlanInput {
            title: "test stale diagnostics".to_string(),
            intent: "verify base_ref and head_ref appear in STALE_SPEC_REVIEW".to_string(),
            todo_ids: vec![],
            proof_hooks: vec![],
            unknowns: vec![],
            human_questions: vec![],
            stop_conditions: vec![],
            unresolved_contradictions: vec![],
            deferred_questions: vec![],
            constraints: crate::plan_governance::ScopeConstraints::default(),
            phases: vec![],
        },
    )
    .unwrap();
    for spec_path in crate::plan_governance::PUBLICATION_REVIEW_SPECS {
        let _ = crate::plan_governance::review_spec(
            root,
            spec_path,
            crate::plan_governance::SpecReviewDisposition::UnchangedWithReason,
            "Reviewed src/lib.rs change; public contract and architecture boundaries are unchanged.",
        )
        .unwrap();
    }

    // Mutate src/lib.rs after review so diff fingerprint becomes stale.
    fs::write(root.join("src/lib.rs"), "pub fn v() -> u32 { 3 }\n").unwrap();
    run_git_checked(root, &["add", "."]);
    run_git_checked(root, &["commit", "-m", "post-review edit"]);

    let err_worktree = verify_publication_spec_reviews(root, &base, None)
        .unwrap_err()
        .to_string();
    assert!(
        err_worktree.contains("STALE_SPEC_REVIEW"),
        "expected STALE_SPEC_REVIEW, got: {err_worktree}"
    );
    assert!(
        err_worktree.contains(&format!("base_ref={base}")),
        "expected base_ref in diagnostic, got: {err_worktree}"
    );
    assert!(
        err_worktree.contains("head_ref=WORKTREE"),
        "expected head_ref=WORKTREE in diagnostic, got: {err_worktree}"
    );

    let err_head = verify_publication_spec_reviews(root, &base, Some("HEAD"))
        .unwrap_err()
        .to_string();
    assert!(
        err_head.contains("head_ref=HEAD"),
        "expected head_ref=HEAD in diagnostic, got: {err_head}"
    );
}

#[test]
fn specs_refresh_updates_existing_dockerfile_and_preserves_absence_2945() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let current = env!("CARGO_PKG_VERSION");

    // 1. Minimal repo with remote CI and stale manifest + stale existing Dockerfile.decapod.
    fs::create_dir_all(root.join(".decapod/managed/specs")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        format!("[package]\nname = \"decapod\"\nversion = \"{current}\"\n"),
    )
    .unwrap();
    fs::write(
        root.join(".decapod/config.toml"),
        "[repo]\nbackend = \"local\"\nbase_branch = \"master\"\n\n[proof]\ncommands = []\nvalidation_github_actions_preflights = true\n",
    )
    .unwrap();
    let stale_dockerfile = "ARG DECAPOD_IMAGE=ghcr.io/decapodlabs/decapod:v0.0.1-debian\nARG DECAPOD_VERSION=0.0.1\nFROM ${DECAPOD_IMAGE}\n";
    let dockerfile_path = crate::plugins::container::managed_dockerfile_path(root);
    fs::write(&dockerfile_path, stale_dockerfile).unwrap();
    refresh_specs_from_codebase(root, &[]).expect("seed valid specs manifest");
    let manifest_path = root.join(LOCAL_PROJECT_SPECS_MANIFEST);
    let seeded_manifest = fs::read_to_string(&manifest_path).unwrap();
    let stale_manifest = seeded_manifest.replace(
        &format!("\"decapod_release\": \"{current}\""),
        "\"decapod_release\": \"0.0.1\"",
    );
    assert_ne!(
        seeded_manifest, stale_manifest,
        "seeded manifest must contain current decapod_release"
    );
    fs::write(&manifest_path, stale_manifest).unwrap();

    // Before refresh, check_review_projections fails closed with RELEASE_PROJECTION_DRIFT
    // and recommends fast `decapod rpc --op specs.refresh`.
    let drift = check_review_projections(root)
        .expect_err("stale manifest and Dockerfile must fail check_review_projections")
        .to_string();
    assert!(drift.contains("RELEASE_PROJECTION_DRIFT"), "{drift}");
    assert!(
        drift.contains("decapod rpc --op specs.refresh"),
        "remediation hint must point to fast specs.refresh: {drift}"
    );
    assert!(
        drift.contains(crate::plugins::container::MANAGED_DOCKERFILE_REL_PATH),
        "{drift}"
    );

    // Refresh refreshes BOTH .manifest.json and existing Dockerfile.decapod cleanly.
    let manifest = refresh_specs_and_existing_managed_dockerfile(root, &[])
        .expect("specs.refresh helper must succeed");
    assert_eq!(manifest.decapod_release, current);
    let updated_dockerfile = fs::read_to_string(&dockerfile_path).unwrap();
    crate::plugins::container::managed_dockerfile_matches_release(&updated_dockerfile, current)
        .expect(
            "existing managed Dockerfile must match running Decapod release after specs.refresh",
        );
    check_review_projections(root)
        .expect("check_review_projections must pass immediately after specs.refresh");

    // 2. Negative control: when Dockerfile.decapod is absent, specs.refresh must NOT create it.
    let dir_no_df = tempfile::tempdir().unwrap();
    let root_no_df = dir_no_df.path();
    fs::create_dir_all(root_no_df.join(".decapod/managed/specs")).unwrap();
    refresh_specs_and_existing_managed_dockerfile(root_no_df, &[])
        .expect("specs.refresh without Dockerfile must succeed");
    assert!(
        !crate::plugins::container::managed_dockerfile_path(root_no_df).exists(),
        "specs.refresh must never spuriously create Dockerfile.decapod when absent"
    );
}
