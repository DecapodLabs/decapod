use std::fs;
use std::process::Command;
use tempfile::TempDir;

#[test]
fn cli_version_flags_and_subcommand_exit_zero_with_zero_side_effects() {
    let expected = env!("CARGO_PKG_VERSION");

    for args in [&["--version"][..], &["-V"][..], &["version"][..]] {
        let dir = TempDir::new().expect("create clean temp dir");
        let output = Command::new(env!("CARGO_BIN_EXE_decapod"))
            .args(args)
            .current_dir(dir.path())
            .env_remove("DECAPOD_SESSION_PASSWORD")
            .env_remove("DECAPOD_AGENT_ID")
            .output()
            .expect("run decapod version command");

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        assert!(
            output.status.success(),
            "expected `decapod {:?}` to exit 0, got {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            args,
            output.status.code()
        );
        assert!(
            stdout.contains(expected),
            "expected `decapod {:?}` stdout to contain `{expected}`, got:\n{stdout}",
            args
        );
        assert!(
            !stderr.to_ascii_lowercase().contains("did you mean") && !stderr.contains("validate"),
            "expected `decapod {:?}` never to suggest `v`/`validate`, got stderr:\n{stderr}",
            args
        );
        let entries: Vec<_> = fs::read_dir(dir.path())
            .expect("read clean temp dir")
            .collect();
        assert!(
            entries.is_empty(),
            "expected `decapod {:?}` to create zero files in empty dir, found: {entries:?}",
            args
        );
    }
}
