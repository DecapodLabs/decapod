//! Slim-kernel extraction contract verification for `internalize` (#2803).

use decapod::core::extracted_plugins::diagnose_extracted_cli_args;

#[test]
fn internalize_surface_reports_optional_plugin_not_installed() {
    let args: Vec<String> = ["decapod", "context", "internalize", "list"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let diag = diagnose_extracted_cli_args(&args).expect("internalize diagnostic");
    assert_eq!(diag.code, "OPTIONAL_PLUGIN_NOT_INSTALLED");
    assert_eq!(diag.plugin_id, "official.context-pack");
    assert_eq!(diag.operation.as_deref(), Some("context.assemble_capsule"));
    assert!(diag.historical_data_preserved);
}
