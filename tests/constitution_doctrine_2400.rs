//! Targeted retrieval, authority-boundary, and doctrine-routing qualification
//! tests for Decapod #2400 (falsifiable, outcome-first engineering and
//! compositional assurance).

#[path = "../assets/build/constitution_admission.rs"]
mod constitution_admission;

use decapod::core::docs;
use serde_json::Value;
#[cfg(feature = "bundled-constitution")]
use std::process::Command;

fn constitution_graph() -> Value {
    serde_json::from_str(include_str!("../assets/constitution.json"))
        .expect("parse assets/constitution.json")
}

#[cfg(feature = "bundled-constitution")]
fn run_decapod(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_decapod"))
        .args(args)
        .output()
        .expect("execute candidate decapod binary")
}

#[test]
fn doctrine_updates_preserve_admission_and_binding_boundaries() {
    let graph = constitution_graph();
    constitution_admission::validate(&graph).expect("constitution admission must pass");

    let nodes = graph["nodes"].as_object().expect("nodes object");
    let advisory_targets = [
        "core/ENGINEERING_EXCELLENCE",
        "methodology/TESTING",
        "methodology/QA",
        "methodology/PRODUCT",
        "methodology/ARCHITECTURE",
        "methodology/KNOWLEDGE",
        "methodology/MEMORY",
        "methodology/METRICS",
        "methodology/RELEASE_MANAGEMENT",
        "methodology/RESEARCH_PRODUCTION",
    ];
    for id in advisory_targets {
        let node = nodes.get(id).unwrap_or_else(|| panic!("missing node {id}"));
        assert_eq!(node["binding"], "advisory", "{id} must remain advisory");
        assert_eq!(node["authority"], "doctrine", "{id} must remain doctrine");
        assert!(
            node.get("authority_review").is_none(),
            "{id} must not carry binding authority_review"
        );
        assert!(
            node.get("enforcement").is_none() && node.get("claims").is_none(),
            "{id} must not claim executable enforcement"
        );
    }

    let methodology = nodes.get("core/METHODOLOGY").expect("core/METHODOLOGY");
    assert_eq!(methodology["binding"], "binding");
    assert_eq!(methodology["authority"], "namespace-router");
    assert_eq!(
        methodology["authority_review"]["enforcement"],
        "not_machine_enforced"
    );
}

#[test]
fn lookup_table_respects_schema_item_bounds() {
    let graph = constitution_graph();
    let lookup = graph["lookup"].as_object().expect("lookup object");
    for (term, refs) in lookup {
        let arr = refs
            .as_array()
            .unwrap_or_else(|| panic!("lookup[{term}] must be array"));
        assert!(
            arr.len() <= 12,
            "lookup[{term}] exceeds schema maxItems=12 (got {})",
            arr.len()
        );
    }
}

#[cfg(feature = "bundled-constitution")]
#[test]
fn targeted_retrieval_fixtures_surface_relevant_doctrine_and_exclude_unrelated() {
    let fixtures: &[(&str, &str, &[&str], &[&str])] = &[
        (
            "terse_feature",
            "terse feature risk-first vertical slice observable outcome",
            &["methodology/PRODUCT", "core/ENGINEERING_EXCELLENCE"],
            &["research/ALPHA_FOLD_2021", "architecture/KUBERNETES"],
        ),
        (
            "state_machine",
            "state machine invariants preconditions postconditions observable refusal mutation testing",
            &["methodology/TESTING"],
            &["research/ALPHA_FOLD_2021", "architecture/KUBERNETES"],
        ),
        (
            "ui_regression",
            "ui regression observable outcome visual evidence accessibility",
            &["methodology/PRODUCT", "methodology/QA"],
            &["research/ALPHA_FOLD_2021", "architecture/KUBERNETES"],
        ),
        (
            "interrupted_task",
            "interrupted task durable continuation context renewal stale context",
            &["methodology/MEMORY", "methodology/RELEASE_MANAGEMENT"],
            &["research/ALPHA_FOLD_2021", "architecture/KUBERNETES"],
        ),
        (
            "cross_module_change",
            "cross-module seam obligation material decision accounting",
            &["methodology/ARCHITECTURE"],
            &["research/ALPHA_FOLD_2021", "architecture/KUBERNETES"],
        ),
    ];

    for (name, query, expected_any, excluded) in fixtures {
        let out = run_decapod(&["constitution", "search", "--query", query, "--limit", "5"]);
        assert!(
            out.status.success(),
            "fixture {name} search failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            expected_any.iter().any(|node| stdout.contains(node)),
            "fixture {name} expected at least one of {expected_any:?} within limit=5, got:\n{stdout}"
        );
        for noise in *excluded {
            assert!(
                !stdout.contains(noise),
                "fixture {name} retrieved unrelated node {noise}:\n{stdout}"
            );
        }
    }
}

#[cfg(feature = "bundled-constitution")]
#[test]
fn embedded_nodes_route_to_existing_mechanisms_and_distinguish_advice_from_authority() {
    let checks: &[(&str, &[&str])] = &[
        (
            "core/ENGINEERING_EXCELLENCE",
            &[
                "risk-first vertical slice",
                "#2036",
                "#2053",
                "advisory doctrine",
            ],
        ),
        (
            "core/METHODOLOGY",
            &[
                "#2147",
                "#2380-#2382",
                "#2045",
                "#2401",
                "advisory judgment",
            ],
        ),
        (
            "methodology/TESTING",
            &[
                "observable refusals",
                "#2381",
                "#2382",
                "#2147",
                "mutation testing",
            ],
        ),
        (
            "methodology/QA",
            &["Compositional assurance", "#2147", "#2382", "denominator"],
        ),
        (
            "methodology/KNOWLEDGE",
            &["#2045", "#2401", "never certifies", "never auto-promotes"],
        ),
        ("methodology/METRICS", &["denominator", "#2046", "#880"]),
    ];

    for (node_id, required_phrases) in checks {
        let out = run_decapod(&["constitution", "get", node_id]);
        assert!(
            out.status.success(),
            "constitution get {node_id} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let body = String::from_utf8_lossy(&out.stdout);
        for phrase in *required_phrases {
            assert!(
                body.contains(phrase),
                "{node_id} missing expected doctrine phrase {phrase:?}"
            );
        }
    }
}

#[test]
fn doctrine_updates_introduce_no_unconditional_extra_ceremony() {
    let root = tempfile::tempdir().expect("tempdir");
    let mandates = docs::resolve_mandates(root.path(), "workspace.ensure");
    assert_eq!(
        mandates.len(),
        3,
        "workspace.ensure mandates must remain the 3 canonical native gates"
    );
}

#[test]
fn editorial_doctrine_and_brand_invariant_embedded_and_retrievable() {
    let graph = constitution_graph();
    let nodes = graph["nodes"].as_object().expect("nodes object");
    assert_eq!(
        nodes.len(),
        241,
        "editorial and brand doctrine reconciliation must preserve canonical 241-node graph"
    );

    for node_id in ["methodology/PRODUCT", "docs/README", "core/DOCS"] {
        let node_json = nodes
            .get(node_id)
            .unwrap_or_else(|| panic!("missing node {node_id}"));
        let body = serde_json::to_string(node_json).unwrap();
        for phrase in [
            "Lead with the capability. Earn the technical conversation.",
            "Mandatory Brand Invariant",
            "DecapodLabs/decapodlabs.github.io",
            "logo-a.png",
            "logo-b.png",
        ] {
            assert!(
                body.contains(phrase),
                "{node_id} missing required editorial/brand doctrine phrase {phrase:?}"
            );
        }
        #[cfg(feature = "bundled-constitution")]
        {
            let out = run_decapod(&["constitution", "get", node_id]);
            assert!(
                out.status.success(),
                "constitution get {node_id} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let cli_body = String::from_utf8_lossy(&out.stdout);
            for phrase in [
                "Lead with the capability. Earn the technical conversation.",
                "Mandatory Brand Invariant",
                "DecapodLabs/decapodlabs.github.io",
                "logo-a.png",
                "logo-b.png",
            ] {
                assert!(
                    cli_body.contains(phrase),
                    "{node_id} CLI output missing required editorial/brand doctrine phrase {phrase:?}"
                );
            }
        }
    }

    #[cfg(feature = "bundled-constitution")]
    {
        let search = run_decapod(&[
            "constitution",
            "search",
            "--query",
            "editorial doctrine brand invariant wordmark",
            "--limit",
            "5",
        ]);
        assert!(search.status.success());
        let stdout = String::from_utf8_lossy(&search.stdout);
        assert!(
            stdout.contains("docs/README") || stdout.contains("methodology/PRODUCT"),
            "editorial/brand search should surface docs/README or methodology/PRODUCT, got:\n{stdout}"
        );
    }
}
