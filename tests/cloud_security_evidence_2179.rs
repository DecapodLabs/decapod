use decapod::core::action_admission::verify_security_readiness_for_candidate;
use decapod::core::schemas::LOCAL_DB_NAME;
use std::{fs, path::Path, process::Command};
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("fixture Git command");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn config(backend: &str, required: bool) -> String {
    format!("[repo]\nbackend = \"{backend}\"\n\n[security]\nrequire_causal_witness = {required}\n")
}

#[test]
fn linked_cloud_checkout_keeps_retained_local_evidence_out_of_readiness() {
    for required in [false, true] {
        let fixture = TempDir::new().expect("isolated test fixture");
        let main = fixture.path().join("repo");
        let checkout = fixture.path().join("linked-cloud");
        let store = main.join(".decapod/data");
        fs::create_dir_all(&store).unwrap();
        git(&main, &["init", "-q", "-b", "master"]);
        git(&main, &["config", "user.name", "Decapod Fixture"]);
        git(&main, &["config", "user.email", "fixture@example.invalid"]);
        let main_config = main.join(".decapod/config.toml");
        fs::write(&main_config, config("local", required)).unwrap();
        git(&main, &["add", ".decapod/config.toml"]);
        git(
            &main,
            &["commit", "-qm", "Establish Local security profile"],
        );
        git(
            &main,
            &[
                "worktree",
                "add",
                "-b",
                "cloud-cutover",
                checkout.to_str().unwrap(),
            ],
        );
        fs::write(
            checkout.join(".decapod/config.toml"),
            config("cloud", required),
        )
        .unwrap();
        let historical_data = store.join(LOCAL_DB_NAME);
        let retained = b"inactive Local fixture evidence";
        fs::write(&historical_data, retained).unwrap();

        let report = verify_security_readiness_for_candidate(&checkout, &store, None)
            .expect("evaluate Cloud policy without opening retained Local evidence");
        assert!(report.cloud_evidence_unavailable);
        assert!(report.reconciled_receipt_digests.is_empty());
        assert_eq!(fs::read(&historical_data).unwrap(), retained);
        assert_eq!(
            report
                .blockers
                .iter()
                .any(|blocker| blocker.code == "SECURITY_CLOUD_EVIDENCE_UNAVAILABLE"),
            required,
        );
        if required {
            assert!(!report.ready);
        }
    }
}
