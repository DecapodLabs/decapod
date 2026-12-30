use std::fs;
use std::process::Command;

#[test]
fn test_agent_docs_command_contracts_alignment() {
    let output = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .arg("--help")
        .output()
        .expect("failed to execute decapod --help");

    let help_text = String::from_utf8_lossy(&output.stdout);

    // Read the command contracts
    let contracts_path = "docs/agent/command-contracts.md";
    let contracts_content =
        fs::read_to_string(contracts_path).expect("failed to read docs/agent/command-contracts.md");

    // Extract documented commands from ## decapod <command> headers
    // Note: The docs use `decapod todo claim` format
    let re = regex::Regex::new(r"## `decapod ([\w\s]+)`").unwrap();

    for cap in re.captures_iter(&contracts_content) {
        let full_cmd = &cap[1];
        let parts: Vec<&str> = full_cmd.split_whitespace().collect();

        if parts.is_empty() {
            continue;
        }

        let root_cmd = parts[0];

        // Verify root command exists in top-level help
        assert!(
            help_text.contains(root_cmd),
            "Documented root command '{root_cmd}' not found in decapod --help"
        );

        // If it's a sub-command (e.g. todo claim), verify it exists in sub-help
        if parts.len() > 1 {
            let sub_cmd = parts[1];
            let sub_help = Command::new(env!("CARGO_BIN_EXE_decapod"))
                .arg(root_cmd)
                .arg("--help")
                .output()
                .expect("failed to execute sub-command help");

            let sub_help_text = String::from_utf8_lossy(&sub_help.stdout);
            assert!(
                sub_help_text.contains(sub_cmd),
                "Documented sub-command '{root_cmd} {sub_cmd}' not found in decapod {root_cmd} --help"
            );
        }
    }
}

#[test]
fn test_config_schema_alignment() {
    // Verify that keys documented in docs/agent/config-schema.md exist in the project config
    let config_docs = fs::read_to_string("docs/agent/config-schema.md")
        .expect("failed to read docs/agent/config-schema.md");

    // Documented keys are in ### repo.key or ### init.key format
    let re = regex::Regex::new(r"### `(repo|init)\.(\w+)`").unwrap();

    // Use capabilities --format json to get the full project config
    let output = Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(["capabilities", "--format", "json"])
        .output()
        .expect("failed to get capabilities");

    let caps_json: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("failed to parse capabilities JSON");

    let config = &caps_json["config"];

    for cap in re.captures_iter(&config_docs) {
        let section = &cap[1];
        let key = &cap[2];

        // Check if the key exists in the corresponding section of the config
        let section_val = &config[section];
        assert!(
            !section_val[key].is_null(),
            "Documented config key '{section}.{key}' not found in decapod capabilities config"
        );
    }
}

#[test]
fn test_mcp_docs_match_current_adapter_boundary() {
    let agent_mcp = fs::read_to_string("docs/agent/mcp.md").expect("read agent MCP docs");
    let book_mcp = fs::read_to_string("docs/book/src/concepts/mcp.md").expect("read book MCP docs");
    let book_interop = fs::read_to_string("docs/book/src/concepts/interoperability.md")
        .expect("read book interoperability docs");
    let agent_first =
        fs::read_to_string("docs/book/src/concepts/agent-first.md").expect("read agent-first docs");

    // Stale claims that Decapod lacks an MCP server or native MCP/A2A adapters must not return.
    for (path, content) in [
        ("docs/agent/mcp.md", &agent_mcp),
        ("docs/book/src/concepts/mcp.md", &book_mcp),
        ("docs/book/src/concepts/interoperability.md", &book_interop),
        ("docs/book/src/concepts/agent-first.md", &agent_first),
    ] {
        assert!(
            !content.contains("does not currently implement an MCP server")
                && !content.contains("does not itself implement an MCP server")
                && !content.contains("not native capabilities of the current binary")
                && !content.contains("not part of the current Decapod binary contract"),
            "{path} contains stale pre-MCP/A2A denial text"
        );
        assert!(
            content.contains("adapter") || content.contains("adapter boundary"),
            "{path} must identify the transport adapter boundary"
        );
    }

    // Both agent and book MCP docs must stay aligned with the shipped schema & CLI contract.
    let shipped_schema = decapod::core::agent_interop::mcp::export_mcp_schema();
    for (path, content) in [
        ("docs/agent/mcp.md", &agent_mcp),
        ("docs/book/src/concepts/mcp.md", &book_mcp),
    ] {
        for required in [
            "decapod mcp serve",
            "decapod mcp schema",
            "decapod mcp config",
            "content-length",
            "jsonl",
            "read-only",
            "--allow-mutations",
            "decapod validate",
        ] {
            assert!(
                content.contains(required),
                "{path} must document shipped MCP contract element '{required}'"
            );
        }
        for version in &shipped_schema.supported_protocol_versions {
            assert!(
                content.contains(version),
                "{path} must document supported MCP protocolVersion '{version}'"
            );
        }
        for tool in &shipped_schema.tools {
            assert!(
                content.contains(&tool.name),
                "{path} must document shipped MCP tool '{}'",
                tool.name
            );
        }
        for resource in &shipped_schema.resources {
            assert!(
                content.contains(&resource.uri),
                "{path} must document shipped MCP resource '{}'",
                resource.uri
            );
        }
    }

    // Embedded agent MCP documentation must match the checked-in docs/agent/mcp.md file.
    let embedded_agent_mcp_raw = decapod::core::assets::get_embedded_doc("docs/agent/mcp.md")
        .expect("docs/agent/mcp.md must be embedded in the binary");
    let embedded_agent_mcp_json: serde_json::Value = serde_json::from_str(&embedded_agent_mcp_raw)
        .expect("embedded docs/agent/mcp.md must be valid structured doc JSON");
    let embedded_agent_mcp = embedded_agent_mcp_json["sections"]["concepts"][0]
        .as_str()
        .expect("embedded docs/agent/mcp.md must expose markdown under sections.concepts[0]");
    assert_eq!(
        embedded_agent_mcp, agent_mcp,
        "embedded docs/agent/mcp.md must stay in sync with workspace docs/agent/mcp.md"
    );

    // Book MCP & interop docs must preserve Grok Build qualification and key distinctions.
    for required in [
        "grok 1.0.77",
        "grok mcp add --scope project decapod -- decapod mcp serve",
        "grok mcp list",
        "grok mcp doctor decapod",
        "grok mcp disable decapod",
        "grok mcp remove --scope project decapod",
        ".grok/config.toml",
        "opt-in project trust",
        "fail open on hook errors",
        "ahead of plan-mode gating",
        "not_run",
        "hosted A2A task server",
        "decapod a2a card",
        "decapod a2a handoff",
        "decapod a2a serve",
        "decapod a2a send",
    ] {
        assert!(
            book_mcp.contains(required),
            "docs/book/src/concepts/mcp.md must document '{required}'"
        );
    }
    assert!(book_interop.contains("decapod mcp serve|schema|config"));
    assert!(book_interop.contains("decapod a2a card|handoff|serve|send"));
    assert!(book_interop.contains("hosted A2A task server"));
    assert!(book_interop.contains("Cooperative host hooks"));

    assert!(agent_mcp.contains("tamper-evident"));
    assert!(agent_mcp.contains("does not authenticate a model provider"));
    assert!(!agent_first.contains("By supporting the **Model Context Protocol (MCP)**"));
}

#[test]
fn test_public_docs_do_not_overclaim_protocol_or_identity_boundaries() {
    let docs = [
        "docs/agent/command-contracts.md",
        "docs/agent/payload-examples.md",
        "docs/agent/mcp.md",
        "docs/book/src/concepts/agent-first.md",
        "docs/book/src/concepts/mcp.md",
        "docs/book/src/concepts/interoperability.md",
        "docs/book/src/mental-model.md",
    ];

    for path in docs {
        let content = fs::read_to_string(path).expect("read public documentation");
        assert!(
            !content.contains("Structured JSON-RPC interface")
                && !content.contains("JSON-RPC payloads")
                && !content.contains("structured CLI or JSON-RPC interface"),
            "{path} must describe Decapod's structured RPC boundary without claiming JSON-RPC 2.0"
        );
    }

    let agent_mcp = fs::read_to_string("docs/agent/mcp.md").expect("read agent MCP docs");
    for issue in [870, 871, 872, 873, 874, 876] {
        assert!(
            agent_mcp.contains(&format!("github.com/DecapodLabs/decapod/issues/{issue}")),
            "agent MCP documentation must link boundary issue #{issue}"
        );
    }
    assert!(agent_mcp.contains("does not authenticate a model provider"));
    assert!(agent_mcp.contains("does not** prove full code delivery"));
}

#[test]
fn test_docs_landing_page_links_local_and_cloud_offerings() {
    let index = fs::read_to_string("docs/book/src/index.md").expect("read docs/book/src/index.md");
    assert!(!index.contains("https://decapodlabs.ai/pricing"));
    assert!(!index.contains("https://decapodlabs.ai/signup"));
    assert!(!index.contains("https://decapodlabs.ai/admin"));
    assert!(index.contains("reference/cloud-projects.html"));
    assert!(index.contains("Darkmatter project docs"));
    assert!(index.contains("https://decapodlabs.ai/darkmatter/"));
    assert!(!index.contains("https://decapodlabs.github.io/"));
    assert!(!index.contains("offerings.html"));
    assert!(index.contains("Decapod Local"));
    assert!(index.contains("Free · Offline · No signup"));
    assert!(index.contains("Darkmatter"));
    assert!(!index.contains("$50/contributor/repo/mo"));
    assert!(!index.contains("$0 surprise overages"));
    assert!(!index.contains("Coming soon"));
    assert!(!index.contains("no public pricing or active purchase route"));
    assert!(index.contains("quickstart.html"));
    assert!(index.contains("METACOGNITION FOR"));
    assert!(!index.contains("HARNESS AI"));
    assert!(!index.contains('—'));

    let quickstart = fs::read_to_string("docs/book/src/quickstart.md")
        .expect("read docs/book/src/quickstart.md");
    assert!(!quickstart.contains("https://decapodlabs.ai/pricing"));
    assert!(!quickstart.contains("https://decapodlabs.ai/signup"));
    assert!(!quickstart.contains("https://decapodlabs.ai/admin"));
    assert!(!quickstart.contains("$50/contributor/repo/mo"));
    assert!(quickstart.contains("https://decapodlabs.ai/darkmatter/"));

    for path in [
        "docs/book/src/introduction.md",
        "docs/book/src/concepts/faq.md",
        "docs/book/src/reference/cloud-projects.md",
        "docs/book/src/reference/propodus.md",
        "docs/book/src/workflows/multi-agent.md",
    ] {
        let content = fs::read_to_string(path).expect("read book page");
        assert!(
            !content.contains("https://decapodlabs.ai/pricing"),
            "{path} must not link to retired /pricing route"
        );
        assert!(
            !content.contains("https://decapodlabs.ai/signup"),
            "{path} must not link to retired /signup route"
        );
        assert!(
            !content.contains("https://decapodlabs.ai/admin"),
            "{path} must not link to retired /admin route"
        );
        assert!(
            content.contains("https://decapodlabs.ai/darkmatter/"),
            "{path} must link to canonical Darkmatter destination"
        );
        assert!(
            !content.contains("$50/contributor/repo/mo"),
            "{path} must not include hidden $50 pricing copy"
        );
    }

    let hbs =
        fs::read_to_string("docs/book/theme/index.hbs").expect("read docs/book/theme/index.hbs");
    assert!(!hbs.contains("https://decapodlabs.ai/pricing"));
    assert!(!hbs.contains("https://decapodlabs.ai/signup"));
    assert!(!hbs.contains("https://decapodlabs.ai/admin"));
    assert!(hbs.contains("https://decapodlabs.ai/darkmatter/"));
    assert!(!hbs.contains("https://decapodlabs.github.io/"));
    assert!(
        !hbs.contains("logo-c.png"),
        "docs/book/theme/index.hbs must use canonical dark-surface logo-b.png, not logo-c.png"
    );
    assert!(
        hbs.contains("https://decapodlabs.ai/assets/logo-a.png")
            && hbs.contains("https://decapodlabs.ai/assets/logo-b.png"),
        "docs/book/theme/index.hbs must reference canonical light (logo-a.png) and dark (logo-b.png) wordmarks"
    );

    let readme = fs::read_to_string("README.md").expect("read README.md");
    assert!(
        readme
            .to_ascii_lowercase()
            .contains("brew install decapodlabs/tap/decapod"),
        "README.md must present Homebrew as primary install method"
    );
    assert!(
        !readme.contains("v0.162.0"),
        "README.md must not retain stale v0.162.0 badge version"
    );
    assert!(
        readme.contains("https://decapodlabs.ai/"),
        "README.md must link canonical https://decapodlabs.ai/"
    );
    assert!(
        readme.contains("docs/conformance/empirical-assurance-report-2704.md"),
        "README.md must link empirical assurance report"
    );

    let css =
        fs::read_to_string("docs/book/src/custom.css").expect("read docs/book/src/custom.css");
    assert!(css.contains(".decapod-header-brand .logo-b"));
    assert!(!css.contains(".decapod-header-brand .logo-c"));
    assert!(css.contains(".decapod-docs-offerings"));
    assert!(css.contains(".decapod-offerings-grid"));
    assert!(css.contains(".decapod-offering-badge.badge-cloud"));
    assert!(css.contains(".decapod-offering-actions"));
    assert!(css.contains("@media(max-width:760px)"));
    assert!(css.contains(":focus-visible"));
    assert!(css.contains("prefers-reduced-motion:reduce"));
}

#[test]
fn test_public_onboarding_flow_and_embedded_product_field_guide_2710() {
    let readme = fs::read_to_string("README.md").expect("read README.md");
    let before_showcase = readme
        .split_once("decapod-showcase.gif")
        .expect("README should place Get started before showcase")
        .0;
    assert!(before_showcase.contains("brew install DecapodLabs/tap/decapod"));
    assert!(before_showcase.contains("use decapod in this repo"));
    assert!(before_showcase.contains("[Documentation](https://decapodlabs.ai/docs/decapod/)"));
    assert!(!before_showcase.contains("decapod init"));
    assert!(!before_showcase.contains("decapod cloud login"));
    assert!(!readme.contains("https://decapodlabs.github.io/decapod/"));
    assert!(readme.contains("cargo binstall decapod"));
    assert!(readme.contains("nix profile install github:DecapodLabs/decapod"));

    let index = fs::read_to_string("docs/book/src/index.md").expect("read docs/book/src/index.md");
    assert!(index.contains("brew install DecapodLabs/tap/decapod"));
    assert!(index.contains("use decapod in this repo"));
    assert!(
        index.find("brew install DecapodLabs/tap/decapod").unwrap()
            < index.find("cargo binstall decapod").unwrap()
    );
    assert!(!index.contains("decapod init"));
    assert!(!index.contains("decapod cloud login"));

    let quickstart = fs::read_to_string("docs/book/src/quickstart.md")
        .expect("read docs/book/src/quickstart.md");
    assert!(quickstart.contains("brew install decapodlabs/tap/decapod"));
    assert!(quickstart.contains("use decapod in this repo"));
    assert!(
        quickstart
            .find("brew install decapodlabs/tap/decapod")
            .unwrap()
            < quickstart.find("cargo binstall decapod").unwrap()
    );
    assert!(quickstart.contains("cargo install decapod --locked"));
    assert!(quickstart.contains("id=\"1-installation-human\""));
    assert!(!quickstart.contains("Run `decapod init` from your repository root"));
    assert!(!quickstart.contains("Interactive terminal setup steps through"));
    assert!(!quickstart.contains("Each teammate signs in per machine with `decapod cloud login`"));
    assert!(!quickstart.contains('—'));

    let field_guide = fs::read_to_string("docs/agent/product-field-guide.md")
        .expect("read docs/agent/product-field-guide.md");
    let embedded_raw = decapod::core::assets::get_embedded_doc("docs/agent/product-field-guide.md")
        .expect("docs/agent/product-field-guide.md must be embedded in the binary");
    let embedded_json: serde_json::Value =
        serde_json::from_str(&embedded_raw).expect("parse embedded product-field-guide JSON");
    assert_eq!(
        embedded_json["sections"]["concepts"][0].as_str().unwrap(),
        field_guide,
        "embedded product-field-guide.md must match workspace file"
    );
    assert!(field_guide.contains("decapod.product-field-guide.v1"));
    assert!(field_guide.contains("https://github.com/omnigent-ai/omnigent/discussions/19237"));
    assert!(field_guide.contains("https://github.com/DecapodLabs/decapod/issues/2693"));
    assert!(field_guide.contains("https://github.com/DecapodLabs/memoria/issues/212"));
    assert!(field_guide.contains("https://decapodlabs.ai/docs/decapod/"));
}

fn find_public_doc_disclosure_violations(path: &str, content: &str) -> Vec<String> {
    let lower = content.to_ascii_lowercase();
    let restricted_patterns: &[(&str, &str)] = &[
        (
            "github.com/decapodlabs/propodus",
            "restricted private repository URL",
        ),
        (
            "decapodlabs/propodus#",
            "restricted private repository issue reference",
        ),
        (
            "editorial-and-brand-doctrine.md",
            "restricted internal doctrine file marker",
        ),
        (
            "private-qualification-1011.md",
            "restricted internal qualification marker",
        ),
        ("do not publish", "restricted do-not-publish marker"),
    ];

    let mut violations = Vec::new();
    for (needle, reason) in restricted_patterns {
        if lower.contains(needle) {
            violations.push(format!("{path}: contains {reason} ('{needle}')"));
        }
    }
    violations
}

fn collect_markdown_files(
    dir: &std::path::Path,
    recursive: bool,
    out: &mut Vec<std::path::PathBuf>,
) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("failed to read directory {}: {err}", dir.display()))
        .map(|entry| entry.expect("read dir entry").path())
        .collect();
    entries.sort();

    for path in entries {
        if path.is_dir() {
            if recursive {
                collect_markdown_files(&path, true, out);
            }
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("md") {
            out.push(path);
        }
    }
}

#[test]
fn test_public_docs_selective_disclosure_boundary() {
    // Negative controls: synthetic restricted markers must always be detected.
    for (label, sample) in [
        (
            "synthetic-private-repo-url",
            "See https://github.com/DecapodLabs/propodus/blob/main/internal/backend/http.go",
        ),
        (
            "synthetic-private-issue-ref",
            "Tracked in DecapodLabs/propodus#999 for server verification.",
        ),
        (
            "synthetic-internal-doctrine",
            "Refer to editorial-and-brand-doctrine.md before publishing.",
        ),
        (
            "synthetic-private-qualification",
            "Details recorded in private-qualification-1011.md.",
        ),
        (
            "synthetic-do-not-publish",
            "Internal draft — DO NOT PUBLISH externally.",
        ),
    ] {
        let violations = find_public_doc_disclosure_violations(label, sample);
        assert!(
            !violations.is_empty(),
            "negative control '{label}' must be flagged by selective-disclosure scanner"
        );
    }

    // Positive controls: legitimate public technical references, CLI usage, and reproducible proof must pass.
    for (label, sample) in [
        (
            "synthetic-public-repo-link",
            "See https://github.com/DecapodLabs/decapod/issues/1937 and DecapodLabs/dactyl#146.",
        ),
        (
            "synthetic-cli-usage",
            "Run `decapod todo claim --id <task-id>` followed by `decapod validate`.",
        ),
        (
            "synthetic-reproducible-proof",
            "Verified via `cargo test --test doc_alignment` (`proven_for_exact_subject`).",
        ),
    ] {
        let violations = find_public_doc_disclosure_violations(label, sample);
        assert!(
            violations.is_empty(),
            "positive control '{label}' must pass selective-disclosure scanner, got: {violations:?}"
        );
    }

    // Scan public documentation surfaces across the repository.
    let mut files = vec![
        std::path::PathBuf::from("README.md"),
        std::path::PathBuf::from("docs/encoding-compatibility.md"),
        std::path::PathBuf::from("docs/security-assurance-matrix.md"),
    ];
    collect_markdown_files(std::path::Path::new("docs/agent"), false, &mut files);
    collect_markdown_files(std::path::Path::new("docs/book/src"), true, &mut files);
    collect_markdown_files(std::path::Path::new("docs/datastore-v2"), false, &mut files);
    collect_markdown_files(std::path::Path::new("docs/architecture"), false, &mut files);

    assert!(
        files.len() >= 10,
        "expected public doc scan set to cover at least 10 markdown files, found {}",
        files.len()
    );

    let mut all_violations = Vec::new();
    for path in &files {
        let path_str = path.to_string_lossy();
        let content = fs::read_to_string(path)
            .unwrap_or_else(|err| panic!("failed to read public doc {path_str}: {err}"));
        all_violations.extend(find_public_doc_disclosure_violations(&path_str, &content));
    }

    assert!(
        all_violations.is_empty(),
        "public documentation selective-disclosure boundary violations:\n{}",
        all_violations.join("\n")
    );
}
