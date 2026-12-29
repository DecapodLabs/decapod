//! Slim-kernel extraction contract verification for `aptitude` (#2803).

use decapod::core::extracted_plugins::diagnose_extracted_cli_args;

#[test]
fn aptitude_surface_reports_optional_plugin_not_installed() {
    let args: Vec<String> = ["decapod", "data", "aptitude", "status"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let diag = diagnose_extracted_cli_args(&args).expect("aptitude diagnostic");
    assert_eq!(diag.code, "OPTIONAL_PLUGIN_NOT_INSTALLED");
    assert_eq!(diag.plugin_id, "official.memory-pack");
    assert_eq!(
        diag.operation.as_deref(),
        Some("memory.correction_guidance")
    );
    assert!(diag.historical_data_preserved);
}
