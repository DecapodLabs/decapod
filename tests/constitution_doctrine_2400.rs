//! Targeted retrieval, authority-boundary, and doctrine-routing qualification
//! tests for Decapod #2400 (falsifiable, outcome-first engineering and
//! compositional assurance).

#[path = "../assets/build/constitution_admission.rs"]
mod constitution_admission;

use decapod::core::docs;
use serde_json::Value;

fn constitution_graph() -> Value {
    serde_json::from_str(include_str!("../assets/constitution.json"))
        .expect("parse assets/constitution.json")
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
    }
}
