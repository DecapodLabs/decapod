use decapod::core::bounded_process::BoundedCommand;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tempfile::TempDir;

fn resolve_decapod_bin() -> PathBuf {
    let cargo_bin = env!("CARGO_BIN_EXE_decapod");
    if let Ok(p) = Path::new(cargo_bin).canonicalize() {
        return p;
    }
    if let Ok(runfiles_dir) = std::env::var("RUNFILES_DIR") {
        let p = Path::new(&runfiles_dir).join("_main").join("decapod");
        if p.exists() {
            return p;
        }
    }
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
    {
        let p = parent.join("decapod");
        if p.exists() {
            return p;
        }
    }
    PathBuf::from(cargo_bin)
}

fn run_decapod(dir: &Path, args: &[&str], extra_env: &[(&str, &str)]) -> std::process::Output {
    let exe = resolve_decapod_bin();
    let mut cmd = Command::new(exe);
    cmd.current_dir(dir)
        .env_remove("MEMORIA_STORE")
        .env_remove("MEMORIA_BIN")
        .env_remove("DECAPOD_MEMORIA_BIN")
        .args(args);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.bounded_output(Duration::from_secs(60))
        .unwrap_or_else(|e| panic!("decapod {args:?} failed to finish: {e}"))
}

fn init_git_repo(dir: &Path) {
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.name", "Test Agent"][..],
        &["config", "user.email", "test@decapodlabs.local"][..],
        &["config", "commit.gpgsign", "false"][..],
        &["commit", "--allow-empty", "-m", "initial"][..],
    ] {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git invocation");
        if !out.status.success() && args[0] == "init" {
            let fallback = Command::new("git")
                .current_dir(dir)
                .args(["init"])
                .output()
                .expect("git init fallback");
            assert!(fallback.status.success(), "git init fallback failed");
        } else {
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

#[test]
fn system_version_text_and_json_expose_embedded_memoria_core_without_mutating_state() {
    let tmp = TempDir::new().unwrap();
    let expected_core = decapod::core::memoria_cli::embedded_memoria_core_version();

    // Text output keeps exact backwards-compatible line 1 and reports embedded memoria-core.
    let text_out = run_decapod(tmp.path(), &["system", "version"], &[]);
    assert!(
        text_out.status.success(),
        "system version text failed: {}",
        String::from_utf8_lossy(&text_out.stderr)
    );
    assert!(text_out.stderr.is_empty());
    let stdout = String::from_utf8_lossy(&text_out.stdout);
    assert!(
        stdout.starts_with(&format!("Decapod version: {}\n", env!("CARGO_PKG_VERSION"))),
        "unexpected text header: {stdout}"
    );
    assert!(
        stdout.contains(&format!("Embedded Memoria core: {expected_core}")),
        "missing embedded memoria-core version in text output: {stdout}"
    );

    // JSON output reports decapod version, memoria_core_version, and memoria metadata.
    let json_out = run_decapod(tmp.path(), &["system", "version", "--format", "json"], &[]);
    assert!(
        json_out.status.success(),
        "system version json failed: {}",
        String::from_utf8_lossy(&json_out.stderr)
    );
    assert!(json_out.stderr.is_empty());
    let payload: Value = serde_json::from_slice(&json_out.stdout).expect("valid JSON");
    assert_eq!(payload["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(payload["memoria_core_version"], expected_core);
    assert_eq!(payload["memoria_core"]["crate"], "memoria-core");
    assert_eq!(payload["memoria_core"]["decapod_dependency"], false);
    assert_eq!(payload["memoria"]["cli_entrypoint"], "decapod memoria");

    // Confirm zero state mutation inside an empty directory.
    assert!(!tmp.path().join(".decapod").exists());
}

#[test]
fn capabilities_json_exposes_embedded_memoria_version_and_subsystem() {
    let tmp = TempDir::new().unwrap();
    let expected_core = decapod::core::memoria_cli::embedded_memoria_core_version();

    let out = run_decapod(tmp.path(), &["capabilities", "--format", "json"], &[]);
    assert!(
        out.status.success(),
        "capabilities --format json failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert_eq!(report["memoria_core_version"], expected_core);
    assert_eq!(report["memoria"]["crate_name"], "memoria-core");
    assert_eq!(report["memoria"]["crate_version"], expected_core);
    assert_eq!(report["memoria"]["cli_entrypoint"], "decapod memoria");
    assert!(
        report["subsystems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "memoria"),
        "missing memoria subsystem in capabilities report"
    );
}

#[test]
fn memoria_discovery_commands_work_offline_without_repo_or_standalone_binary() {
    let tmp = TempDir::new().unwrap();
    let empty_bin_dir = tmp.path().join("empty-path");
    std::fs::create_dir_all(&empty_bin_dir).unwrap();
    let empty_path = empty_bin_dir.to_string_lossy().to_string();
    let env_override = [("PATH", empty_path.as_str())];

    let ver = run_decapod(tmp.path(), &["memoria", "version"], &env_override);
    assert!(ver.status.success());
    let ver_json: Value = serde_json::from_slice(&ver.stdout).unwrap();
    assert_eq!(ver_json["schema_version"], "decapod.memoria-version.v1");
    assert_eq!(ver_json["memoria"]["standalone_cli_available"], false);
    assert_eq!(ver_json["decapod_required_for_core"], false);

    let disc = run_decapod(tmp.path(), &["memoria", "discover"], &env_override);
    assert!(disc.status.success());
    let disc_json: Value = serde_json::from_slice(&disc.stdout).unwrap();
    assert_eq!(disc_json["embedded_in_decapod"], true);
    assert_eq!(disc_json["version"], 2);
    assert_eq!(disc_json["max_datagram_bytes"], 256);

    let schema = run_decapod(tmp.path(), &["memoria", "schema"], &env_override);
    assert!(schema.status.success());
    let schema_json: Value = serde_json::from_slice(&schema.stdout).unwrap();
    assert_eq!(schema_json["dimension_count"], 14);
}

#[test]
fn memoria_repo_store_lifecycle_works_without_standalone_memoria_binary() {
    let tmp = TempDir::new().unwrap();
    init_git_repo(tmp.path());

    let init = run_decapod(tmp.path(), &["memoria", "init"], &[]);
    assert!(
        init.status.success(),
        "memoria init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    let init_json: Value = serde_json::from_slice(&init.stdout).unwrap();
    assert_eq!(init_json["status"], "ok");
    assert_eq!(init_json["mode"], "repo_memoria");

    let rem = run_decapod(
        tmp.path(),
        &[
            "memoria",
            "remember",
            "--title",
            "Darkmatter Bundle Contract",
            "--content",
            "Darkmatter bundles Decapod which embeds memoria-core for offline knowledge recall",
            "--scope",
            "architecture",
            "--tags",
            "darkmatter,memoria",
        ],
        &[],
    );
    assert!(
        rem.status.success(),
        "memoria remember failed: {}",
        String::from_utf8_lossy(&rem.stderr)
    );
    let rem_json: Value = serde_json::from_slice(&rem.stdout).unwrap();
    assert_eq!(rem_json["status"], "ok");
    assert_eq!(rem_json["mode"], "repo_memoria");

    let status = run_decapod(tmp.path(), &["memoria", "status"], &[]);
    assert!(status.status.success());
    let status_json: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status_json["active_entry_count"], 1);

    let recall = run_decapod(tmp.path(), &["memoria", "recall", "Darkmatter"], &[]);
    assert!(recall.status.success());
    let recall_json: Value = serde_json::from_slice(&recall.stdout).unwrap();
    assert_eq!(recall_json["count"], 1);
    assert!(
        recall_json["results"][0]["content"]
            .as_str()
            .unwrap()
            .contains("memoria-core")
    );
}

#[test]
fn memoria_external_git_store_lifecycle_and_nested_git_rejection() {
    let tmp = TempDir::new().unwrap();
    let ext_store = tmp.path().join("personal-memoria");
    let store_str = ext_store.to_string_lossy().to_string();

    let init = run_decapod(tmp.path(), &["memoria", "--store", &store_str, "init"], &[]);
    assert!(
        init.status.success(),
        "external memoria init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );

    let rem = run_decapod(
        tmp.path(),
        &[
            "memoria",
            "remember",
            "--store",
            &store_str,
            "--title",
            "Glacier Note",
            "--content",
            "Embedded memoria-core captures valid v2 datagrams without external memoria CLI",
            "--tags",
            "glacier,embedded",
        ],
        &[],
    );
    assert!(
        rem.status.success(),
        "external memoria remember failed: {}",
        String::from_utf8_lossy(&rem.stderr)
    );
    let rem_json: Value = serde_json::from_slice(&rem.stdout).unwrap();
    assert_eq!(rem_json["mode"], "git_native_store");
    assert_eq!(rem_json["node_id"], 1);

    let status = run_decapod(
        tmp.path(),
        &["memoria", "status", "--store", &store_str],
        &[],
    );
    assert!(status.status.success());
    let st_json: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(st_json["store"]["nodes"], 1);

    let recall = run_decapod(
        tmp.path(),
        &[
            "memoria",
            "recall",
            "Glacier datagrams",
            "--store",
            &store_str,
        ],
        &[],
    );
    assert!(
        recall.status.success(),
        "external memoria recall failed: {}",
        String::from_utf8_lossy(&recall.stderr)
    );
    let rec_json: Value = serde_json::from_slice(&recall.stdout).unwrap();
    assert!(!rec_json["result"]["results"].as_array().unwrap().is_empty());

    let search = run_decapod(
        tmp.path(),
        &["memoria", "search", "datagrams", "--store", &store_str],
        &[],
    );
    assert!(
        search.status.success(),
        "external memoria search failed: {}",
        String::from_utf8_lossy(&search.stderr)
    );
    let search_json: Value = serde_json::from_slice(&search.stdout).unwrap();
    assert!(
        !search_json["result"]["nodes"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Nested git store inside `.decapod/` must fail closed.
    let nested = tmp.path().join(".decapod").join("memoria");
    let nested_str = nested.to_string_lossy().to_string();
    let bad = run_decapod(
        tmp.path(),
        &["memoria", "init", "--store", &nested_str],
        &[],
    );
    assert!(!bad.status.success());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(
        stderr.contains("MEMORIA_NESTED_GIT_FORBIDDEN"),
        "expected MEMORIA_NESTED_GIT_FORBIDDEN, got: {stderr}"
    );
}

#[test]
#[cfg(unix)]
fn memoria_exec_rejects_missing_and_checkout_supplied_binaries() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    init_git_repo(tmp.path());

    // 1. Checkout-supplied fake `memoria` executable MUST be rejected fail-closed.
    let fake_bin = tmp.path().join("memoria");
    std::fs::write(
        &fake_bin,
        "#!/bin/sh\necho '{\"version\":2,\"max_datagram_bytes\":256}'\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let fake_str = fake_bin.to_string_lossy().to_string();

    let untrusted = run_decapod(
        tmp.path(),
        &["memoria", "exec", "--", "--version"],
        &[("DECAPOD_MEMORIA_BIN", fake_str.as_str())],
    );
    assert!(!untrusted.status.success());
    let stderr = String::from_utf8_lossy(&untrusted.stderr);
    assert!(
        stderr.contains("MEMORIA_CLI_UNTRUSTED_BINARY"),
        "expected MEMORIA_CLI_UNTRUSTED_BINARY, got: {stderr}"
    );

    // 2. Missing standalone binary outside checkout fails closed with MEMORIA_CLI_UNAVAILABLE.
    let missing = tmp.path().join("nonexistent-memoria");
    let missing_str = missing.to_string_lossy().to_string();
    let unavailable = run_decapod(
        tmp.path(),
        &["memoria", "exec", "--", "--version"],
        &[("DECAPOD_MEMORIA_BIN", missing_str.as_str())],
    );
    assert!(!unavailable.status.success());
    let stderr_missing = String::from_utf8_lossy(&unavailable.stderr);
    assert!(
        stderr_missing.contains("MEMORIA_CLI_UNAVAILABLE"),
        "expected MEMORIA_CLI_UNAVAILABLE, got: {stderr_missing}"
    );
}
