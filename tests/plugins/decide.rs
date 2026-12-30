//! Slim-kernel extraction contract verification for `decide` (#2803).

use decapod::core::extracted_plugins::diagnose_extracted_cli_args;

#[test]
fn decide_surface_reports_optional_plugin_not_installed() {
    let args: Vec<String> = ["decapod", "decide", "list"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let diag = diagnose_extracted_cli_args(&args).expect("decide diagnostic");
    assert_eq!(diag.code, "OPTIONAL_PLUGIN_NOT_INSTALLED");
    assert_eq!(diag.plugin_id, "official.formal-verify");
    assert_eq!(
        diag.operation.as_deref(),
        Some("formal.synthesize_obligations")
    );
    assert!(diag.historical_data_preserved);
}
