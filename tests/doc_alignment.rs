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
    assert!(index.contains("https://decapodlabs.ai/pricing"));
    assert!(index.contains("https://decapodlabs.ai/signup"));
    assert!(index.contains("https://decapodlabs.ai/admin"));
    assert!(!index.contains("https://decapodlabs.github.io/"));
    assert!(!index.contains("offerings.html"));
    assert!(index.contains("Decapod Local"));
    assert!(index.contains("Free · Offline · No signup"));
    assert!(index.contains("Decapod Cloud"));
    assert!(index.contains("$50/contributor/repo/mo"));
    assert!(index.contains("$552/yr"));
    assert!(index.contains("$0 surprise overages"));
    assert!(!index.contains("included ceilings capped at 80%"));
    assert!(!index.contains("Coming soon"));
    assert!(!index.contains("no public pricing or active purchase route"));
    assert!(index.contains("quickstart.html"));
    assert!(index.contains("METACOGNITION FOR"));
    assert!(!index.contains("HARNESS AI"));
    assert!(!index.contains('—'));

    let quickstart = fs::read_to_string("docs/book/src/quickstart.md")
        .expect("read docs/book/src/quickstart.md");
    assert!(quickstart.contains("https://decapodlabs.ai/pricing"));
    assert!(quickstart.contains("$50/contributor/repo/mo"));
    assert!(quickstart.contains("$552/yr"));
    assert!(quickstart.contains("$0 surprise overages"));
    assert!(quickstart.contains("https://decapodlabs.ai/signup"));
    assert!(quickstart.contains("https://decapodlabs.ai/admin"));

    for path in [
        "docs/book/src/introduction.md",
        "docs/book/src/concepts/faq.md",
        "docs/book/src/reference/cloud-projects.md",
        "docs/book/src/reference/propodus.md",
        "docs/book/src/workflows/multi-agent.md",
    ] {
        let content = fs::read_to_string(path).expect("read book page");
        assert!(
            content.contains("https://decapodlabs.ai/pricing"),
            "{path} must link to restored /pricing route"
        );
        assert!(
            content.contains("$50/contributor/repo/mo"),
            "{path} must include restored $50/contributor/repo/mo pricing copy"
        );
        assert!(
            content.contains("$552/yr"),
            "{path} must include annual $552/yr pricing copy"
        );
        assert!(
            content.contains("$0 surprise overages"),
            "{path} must include $0 surprise overages copy"
        );
    }

    let hbs =
        fs::read_to_string("docs/book/theme/index.hbs").expect("read docs/book/theme/index.hbs");
    assert!(hbs.contains("https://decapodlabs.ai/cloud/"));
    assert!(hbs.contains("https://decapodlabs.ai/pricing"));
    assert!(hbs.contains("https://decapodlabs.ai/products.html"));
    assert!(hbs.contains("https://decapodlabs.ai/decapod.html"));
    assert!(hbs.contains("https://decapodlabs.ai/admin"));
    assert!(!hbs.contains("decapod-docs-chip"));
    assert!(!hbs.contains("https://decapodlabs.github.io/"));

    let css =
        fs::read_to_string("docs/book/src/custom.css").expect("read docs/book/src/custom.css");
    assert!(css.contains(".decapod-docs-offerings"));
    assert!(css.contains(".decapod-offerings-grid"));
    assert!(css.contains(".decapod-offering-badge.badge-cloud"));
    assert!(css.contains(".decapod-offering-actions"));
    assert!(css.contains("@media(max-width:760px)"));
    assert!(css.contains(":focus-visible"));
    assert!(css.contains("prefers-reduced-motion:reduce"));
}

#[test]
fn test_public_docs_and_specs_commercial_confidentiality() {
    let patterns = [
        (
            "provider_entitlement_ratio",
            regex::Regex::new(
                r"(?i)\b(?:free[- ]tier[- ]equivalent|free[- ]tier\s+baseline|supabase\s+(?:resource|allocation|free[- ]tier|cap|limit|allowance|baseline)|cloudflare\s+(?:resource|allocation|free[- ]tier|cap|limit|allowance)|provider\s+(?:allowance|allocation|free[- ]tier|subsidy)|[0-9]{1,3}%\s+of\s+(?:our|the|a)?\s*(?:defined\s+)?(?:free[- ]tier|supabase|cloudflare|provider|upstream)\b)",
            )
            .unwrap(),
        ),
        (
            "economic_model_disclosure",
            regex::Regex::new(
                r"(?i)\b(?:gross\s+margin|contribution\s+margin|profitability\s+model|marginal\s+cost|cost_basis_status|conservative_unverified|2026_12_03_econ|fixed\s+infrastructure\s+(?:cost|expenditure)|break[- ]even\s+(?:unit|threshold|cohort)|unit\s+economics)\b",
            )
            .unwrap(),
        ),
        (
            "internal_capacity_policy",
            regex::Regex::new(
                r"(?i)\b(?:scaling\s+headroom|pooled\s+platform\s+infrastructure|aggregate\s+(?:capacity|entitlement)\s+ceiling|physical\s+capacity\s+(?:protection|threshold)|reserved\s+(?:provider\s+)?headroom|20%\s+headroom|80%\s+aggregate)\b",
            )
            .unwrap(),
        ),
    ];

    let mut targets = Vec::new();
    fn collect_md(dir: &str, out: &mut Vec<String>) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if let Some(s) = path.to_str() {
                        collect_md(s, out);
                    }
                } else if path.extension().and_then(|e| e.to_str()) == Some("md")
                    && let Some(s) = path.to_str()
                {
                    out.push(s.to_string());
                }
            }
        }
    }
    collect_md("docs/book/src", &mut targets);
    collect_md("docs/agent", &mut targets);
    collect_md(".decapod/managed/specs", &mut targets);
    targets.push("README.md".to_string());
    targets.sort();

    let mut violations = Vec::new();
    for path in targets {
        let content = fs::read_to_string(&path).expect("read public markdown");
        for (label, rx) in &patterns {
            if rx.is_match(&content) {
                violations.push(format!("{path}:{label}"));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "Commercial confidentiality violations in public docs/specs: {}",
        violations.join(", ")
    );
}
