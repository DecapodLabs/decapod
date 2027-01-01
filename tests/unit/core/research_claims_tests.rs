// Moved from src/decapod/core/research_claims.rs
use super::*;

#[test]
fn embedded_schema_is_closed_over_object_fields() {
    validate_schema_document().expect("claims schema should be strict and valid");
}

// CI runs the complete library suite even for documentation-only changes.
#[test]
fn public_research_evidence_is_reproducible() {
    let result = std::process::Command::new("python3")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["-I", "-B", "tests/test_research_packages.py"])
        .output()
        .expect("python3 is required for public research verification");
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
