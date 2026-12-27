// Moved from src/decapod/lib.rs
use super::*;

fn adapter_error(
    kind: memoria_core::data_handler::AdapterErrorKind,
    code: Option<&str>,
) -> error::DecapodError {
    error::DecapodError::DactylError(memoria_core::data_handler::DactylError::Adapter {
        kind,
        code: code.map(str::to_owned),
        message: code.unwrap_or("maintenance failure").to_owned(),
    })
}

#[test]
fn maintenance_diagnostics_preserve_dactyl_failure_classes() {
    assert_eq!(
        database_diagnostic_status(&adapter_error(
            memoria_core::data_handler::AdapterErrorKind::Corrupt,
            Some("malformed_database"),
        )),
        "corrupt"
    );
    assert_eq!(
        database_diagnostic_status(&adapter_error(
            memoria_core::data_handler::AdapterErrorKind::Busy,
            Some("busy"),
        )),
        "locked"
    );
    assert_eq!(
        database_diagnostic_status(&adapter_error(
            memoria_core::data_handler::AdapterErrorKind::Conflict,
            Some("open_connections"),
        )),
        "locked"
    );
    assert_eq!(
        database_diagnostic_status(&adapter_error(
            memoria_core::data_handler::AdapterErrorKind::Capability,
            Some("unsupported_journal_mode"),
        )),
        "unsupported"
    );
    assert_eq!(
        database_diagnostic_status(&adapter_error(
            memoria_core::data_handler::AdapterErrorKind::Storage,
            Some("recovery_failed"),
        )),
        "recovery_failed"
    );
    assert_eq!(
        database_diagnostic_status(&adapter_error(
            memoria_core::data_handler::AdapterErrorKind::Storage,
            Some("recovery_rollback_failed"),
        )),
        "recovery_rollback_failed"
    );
}

#[test]
fn secure_recovery_refusals_keep_their_typed_diagnostics() {
    use memoria_core::data_handler::AdapterErrorKind;
    for (kind, code, status) in [
        (
            AdapterErrorKind::Unavailable,
            "recovery_reopen_failed",
            "recovery_failed",
        ),
        (
            AdapterErrorKind::Storage,
            "recovery_sync_failed",
            "recovery_failed",
        ),
        (
            AdapterErrorKind::Capability,
            "secure_recovery_unsupported",
            "unsupported",
        ),
        (
            AdapterErrorKind::Capability,
            "recovery_metadata_unsupported",
            "unsupported",
        ),
        (
            AdapterErrorKind::Authorization,
            "recovery_ownership_unavailable",
            "unavailable",
        ),
        (
            AdapterErrorKind::Conflict,
            "recovery_path_changed",
            "conflict",
        ),
        (
            AdapterErrorKind::Conflict,
            "unsafe_recovery_mode",
            "conflict",
        ),
    ] {
        let error = adapter_error(kind, Some(code));
        assert_eq!(database_diagnostic_status(&error), status, "{code}");
        assert_eq!(database_failure_code(&error).as_deref(), Some(code));
    }
}
