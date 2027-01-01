//! Integration and negative-control tests for #2849:
//! Automated Release Archive CLI Subcommand-Surface Parity Gate.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn repo_root() -> PathBuf {
    match (
        std::env::var_os("TEST_SRCDIR"),
        std::env::var_os("TEST_WORKSPACE"),
    ) {
        (Some(runfiles), Some(workspace)) => Path::new(&runfiles).join(workspace),
        _ => Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf(),
    }
}

fn parity_script() -> PathBuf {
    repo_root().join("assets/tools/verify_release_cli_parity.sh")
}

fn cli_rs_path() -> PathBuf {
    repo_root().join("src/decapod/cli.rs")
}

fn decapod_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_decapod"))
}

fn run_parity(args: &[&str]) -> Output {
    Command::new("bash")
        .arg(parity_script())
        .args(args)
        .output()
        .expect("execute verify_release_cli_parity.sh")
}

fn pack_tar_archive(
    temp: &TempDir,
    archive_name: &str,
    binary_src: &Path,
    use_xz: bool,
) -> PathBuf {
    let stage = temp.path().join(format!("stage-{archive_name}"));
    let inner = stage.join("decapod-test-target");
    fs::create_dir_all(&inner).unwrap();
    let dest = inner.join("decapod");
    fs::copy(binary_src, &dest).unwrap();
    fs::set_permissions(&dest, fs::Permissions::from_mode(0o755)).unwrap();

    let archive = temp.path().join(archive_name);
    let flag = if use_xz { "-cJf" } else { "-czf" };
    let status = Command::new("tar")
        .env("XZ_OPT", "-0")
        .args([flag])
        .arg(&archive)
        .arg("-C")
        .arg(&stage)
        .arg("decapod-test-target")
        .status()
        .expect("pack release tar archive");
    assert!(status.success(), "tar {flag} failed for {archive_name}");
    archive
}

fn write_mock_decapod(
    path: &Path,
    version: &str,
    supported_subcommands: &[&str],
    capabilities_json: &str,
) {
    let mut help_lines = String::from("Usage: decapod [OPTIONS] <COMMAND>\n\nCommands:\n");
    for cmd in supported_subcommands {
        help_lines.push_str(&format!("  {cmd}   Mock {cmd} subcommand\n"));
    }
    help_lines.push_str("  help   Print this message\n");

    let case_arms = supported_subcommands
        .iter()
        .map(|cmd| format!("  {cmd}) echo \"Usage: decapod {cmd} [OPTIONS]\"; exit 0 ;;"))
        .collect::<Vec<_>>()
        .join("\n");

    let script = format!(
        r#"#!/usr/bin/env bash
set -euo pipefail
case "${{1:-}}" in
  --version)
    echo "decapod {version}"
    exit 0
    ;;
  --help|-h)
    cat <<'HELP'
{help_lines}HELP
    exit 0
    ;;
  capabilities)
    if [ "${{2:-}}" = "--help" ]; then
      echo "Usage: decapod capabilities [OPTIONS]"
      exit 0
    fi
    cat <<'JSON'
{capabilities_json}
JSON
    exit 0
    ;;
{case_arms}
  *)
    echo "error: unrecognized subcommand '${{1:-}}'" >&2
    exit 2
    ;;
esac
"#
    );
    fs::write(path, script).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn docker_probe_preserves_caller_identity_and_cleans_up_on_success_and_failure() {
    let temp = TempDir::new().unwrap();
    let runner = temp.path().join("runner temp");
    fs::create_dir(&runner).unwrap();
    let archive = pack_tar_archive(&temp, "release.tar.gz", &decapod_bin(), false);

    // Translate the bind mounts so the real probe writes its nested results
    // without needing a Docker daemon in Cargo or Bazel test environments.
    let docker = temp.path().join("docker");
    fs::write(
        &docker,
        r#"#!/usr/bin/env bash
set -euo pipefail
[[ "$1" == run ]]
shift
while (( $# )); do
  case "$1" in
    --rm) shift ;;
    --platform) shift 2 ;;
    --user) user="$2"; shift 2 ;;
    -e) home="$2"; shift 2 ;;
    -v)
      case "$2" in
        *:/probe:ro) extract="${2%:/probe:ro}" ;;
        *:/out:rw) out="${2%:/out:rw}" ;;
        *:/run_probe.sh:ro) probe="${2%:/run_probe.sh:ro}" ;;
      esac
      shift 2 ;;
    debian:bookworm-slim) shift; break ;;
    *) exit 2 ;;
  esac
done
[[ "${user:-}" == "$(id -u):$(id -g)" && "${home:-}" == HOME=/tmp ]] || {
  echo "expected caller UID:GID and HOME=/tmp" >&2
  exit 1
}
[[ "$1" == bash && "$2" == /run_probe.sh ]]
HOME="$out/work" bash "$probe" "$extract/${3#/probe/}" "$out/${4#/out/}" "$out" "$out/work"
test -s "$out/subcmds/validate.stdout"
echo probed >> "$0.calls"
"#,
    )
    .unwrap();
    fs::set_permissions(&docker, fs::Permissions::from_mode(0o755)).unwrap();
    let original = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(
        std::iter::once(temp.path().to_owned()).chain(std::env::split_paths(&original)),
    )
    .unwrap();
    for (required, expected) in [("validate", "pass"), ("absent-command", "fail")] {
        let receipt = temp.path().join(format!("{required}.json"));
        let result = Command::new("bash")
            .arg(parity_script())
            .env("PATH", &path)
            .env("RUNNER_TEMP", &runner)
            .arg("--archive")
            .arg(&archive)
            .args([
                "--docker-image",
                "debian:bookworm-slim",
                "--docker-platform",
                "linux/arm64",
                "--require-subcommand",
                required,
            ])
            .arg("--json-out")
            .arg(&receipt)
            .output()
            .unwrap();
        assert_eq!(result.status.success(), expected == "pass", "{result:?}");
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(receipt).unwrap()).unwrap();
        assert_eq!(report["status"], expected);
        if expected == "fail" {
            assert_eq!(report["missing_subcommands"], serde_json::json!([required]));
        }
        assert!(fs::read_dir(&runner).unwrap().next().is_none());
    }
    assert_eq!(
        fs::read_to_string(docker.with_extension("calls")).unwrap(),
        "probed\nprobed\n"
    );
}

#[test]
fn real_compiled_release_archive_passes_cli_surface_and_reference_parity() {
    let temp = TempDir::new().unwrap();
    let bin = decapod_bin();
    let cli_rs = cli_rs_path();
    let expected_ver = env!("CARGO_PKG_VERSION");

    // 1. Full `.tar.xz` parity: extracted release binary vs `--source-cli` + `--reference-binary`.
    let archive_xz = pack_tar_archive(&temp, "decapod-test-target.tar.xz", &bin, true);
    let receipt_xz_path = temp.path().join("tar-xz.receipt.json");
    let out_xz = run_parity(&[
        "--archive",
        archive_xz.to_str().unwrap(),
        "--expected-version",
        expected_ver,
        "--source-cli",
        cli_rs.to_str().unwrap(),
        "--reference-binary",
        bin.to_str().unwrap(),
        "--target",
        "test-native-xz",
        "--json-out",
        receipt_xz_path.to_str().unwrap(),
    ]);
    let stdout_xz = String::from_utf8_lossy(&out_xz.stdout);
    let stderr_xz = String::from_utf8_lossy(&out_xz.stderr);
    assert!(
        out_xz.status.success(),
        "expected parity PASS for tar.xz:\nstdout:\n{stdout_xz}\nstderr:\n{stderr_xz}"
    );
    assert!(stdout_xz.contains("PASS: release CLI parity verified"));

    let receipt: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&receipt_xz_path).unwrap()).unwrap();
    assert_eq!(receipt["schema"], "decapod.release-cli-parity.v1");
    assert_eq!(receipt["status"], "pass");
    assert_eq!(receipt["observed_version"], expected_ver);
    assert_eq!(receipt["reference_compared"], true);
    assert_eq!(receipt["missing_subcommands"].as_array().unwrap().len(), 0);
    assert!(
        receipt["checked_subcommands_count"].as_u64().unwrap() >= 40,
        "must verify full source-declared CLI surface: {receipt}"
    );
    assert!(receipt["capabilities_count"].as_u64().unwrap() > 0);
    assert!(receipt["subsystems_count"].as_u64().unwrap() > 0);

    // 2. Also exercise `.tar.gz` extraction path against default baseline core subcommands.
    let archive_gz = pack_tar_archive(&temp, "decapod-test-target.tar.gz", &bin, false);
    let out_gz = run_parity(&[
        "--archive",
        archive_gz.to_str().unwrap(),
        "--expected-version",
        expected_ver,
        "--target",
        "test-native-gz",
    ]);
    let stdout_gz = String::from_utf8_lossy(&out_gz.stdout);
    let stderr_gz = String::from_utf8_lossy(&out_gz.stderr);
    assert!(
        out_gz.status.success(),
        "expected parity PASS for tar.gz:\nstdout:\n{stdout_gz}\nstderr:\n{stderr_gz}"
    );
    assert!(stdout_gz.contains("PASS: release CLI parity verified"));
}

#[test]
fn feature_stripped_archive_missing_marketplace_or_plugin_fails_closed() {
    let temp = TempDir::new().unwrap();
    let base_caps = r#"{"version":"0.206.2","subsystems":[{"name":"todo"},{"name":"workspace"}],"capabilities":[{"name":"todo.add"},{"name":"validate"}]}"#;

    // Negative control 1 (exact #2849 regression): release binary omits `marketplace`
    // (exits 2 on `decapod marketplace --help`) while exposing other core commands.
    let stripped_market = temp.path().join("decapod-no-marketplace");
    write_mock_decapod(
        &stripped_market,
        "0.206.2",
        &[
            "plugin",
            "ext",
            "govern",
            "workspace",
            "validate",
            "capabilities",
            "todo",
            "session",
            "rpc",
            "state",
            "action",
        ],
        base_caps,
    );
    let archive = pack_tar_archive(&temp, "stripped-market.tar.xz", &stripped_market, true);
    let out = run_parity(&[
        "--archive",
        archive.to_str().unwrap(),
        "--expected-version",
        "0.206.2",
        "--require-subcommand",
        "marketplace",
        "--require-subcommand",
        "plugin",
        "--require-subcommand",
        "ext",
        "--require-subcommand",
        "govern",
        "--require-subcommand",
        "workspace",
        "--require-subcommand",
        "validate",
    ]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "stripped binary missing `marketplace` must fail parity gate"
    );
    assert!(
        stderr.contains("RELEASE_CLI_PARITY_FAILED") && stderr.contains("marketplace"),
        "expected RELEASE_CLI_PARITY_FAILED citing marketplace, got:\n{stderr}"
    );

    // Negative control 2: release binary omits `plugin` and `ext`.
    let stripped_ext = temp.path().join("decapod-no-plugin-ext");
    write_mock_decapod(
        &stripped_ext,
        "0.206.2",
        &[
            "marketplace",
            "govern",
            "workspace",
            "validate",
            "capabilities",
            "todo",
            "session",
            "rpc",
            "state",
            "action",
        ],
        base_caps,
    );
    let archive_ext = pack_tar_archive(&temp, "stripped-ext.tar.gz", &stripped_ext, false);
    let out_ext = run_parity(&[
        "--archive",
        archive_ext.to_str().unwrap(),
        "--expected-version",
        "0.206.2",
        "--require-subcommand",
        "marketplace",
        "--require-subcommand",
        "plugin",
    ]);
    let stderr_ext = String::from_utf8_lossy(&out_ext.stderr);
    assert!(
        !out_ext.status.success(),
        "stripped binary missing `plugin` and `ext` must fail parity gate"
    );
    assert!(stderr_ext.contains("RELEASE_CLI_PARITY_FAILED"));
    assert!(stderr_ext.contains("plugin") && stderr_ext.contains("ext"));
}

#[test]
fn capability_schema_divergence_and_version_mismatch_fail_closed() {
    let temp = TempDir::new().unwrap();
    let full_cmds = &[
        "marketplace",
        "plugin",
        "ext",
        "govern",
        "workspace",
        "validate",
        "capabilities",
        "todo",
        "session",
        "rpc",
        "state",
        "action",
    ];
    let ref_caps = r#"{"version":"0.206.2","subsystems":[{"name":"todo"},{"name":"workspace"},{"name":"marketplace"}],"capabilities":[{"name":"todo.add"},{"name":"marketplace.install"}]}"#;
    let stripped_caps = r#"{"version":"0.206.2","subsystems":[{"name":"todo"},{"name":"workspace"}],"capabilities":[{"name":"todo.add"}]}"#;

    let ref_bin = temp.path().join("ci-decapod");
    write_mock_decapod(&ref_bin, "0.206.2", full_cmds, ref_caps);

    // Negative control 3: same subcommands, but capabilities JSON omits a subsystem/capability
    // present in the CI reference binary.
    let cand_caps_bin = temp.path().join("release-decapod-caps-drift");
    write_mock_decapod(&cand_caps_bin, "0.206.2", full_cmds, stripped_caps);
    let archive_caps = pack_tar_archive(&temp, "caps-drift.tar.gz", &cand_caps_bin, false);
    let out_caps = run_parity(&[
        "--archive",
        archive_caps.to_str().unwrap(),
        "--reference-binary",
        ref_bin.to_str().unwrap(),
        "--expected-version",
        "0.206.2",
    ]);
    let stderr_caps = String::from_utf8_lossy(&out_caps.stderr);
    assert!(
        !out_caps.status.success(),
        "capabilities schema divergence must fail parity gate"
    );
    assert!(
        stderr_caps.contains("RELEASE_CLI_PARITY_FAILED")
            && stderr_caps.contains("capabilities_subsystem_parity_mismatch")
            && stderr_caps.contains("capabilities_parity_mismatch"),
        "expected capability parity errors, got:\n{stderr_caps}"
    );

    // Negative control 4: version mismatch against expected release version.
    let wrong_ver_bin = temp.path().join("release-decapod-wrong-ver");
    write_mock_decapod(&wrong_ver_bin, "0.205.0", full_cmds, ref_caps);
    let archive_ver = pack_tar_archive(&temp, "wrong-ver.tar.gz", &wrong_ver_bin, false);
    let out_ver = run_parity(&[
        "--archive",
        archive_ver.to_str().unwrap(),
        "--expected-version",
        "0.206.2",
    ]);
    let stderr_ver = String::from_utf8_lossy(&out_ver.stderr);
    assert!(
        !out_ver.status.success(),
        "version mismatch must fail parity gate"
    );
    assert!(
        stderr_ver.contains("RELEASE_CLI_PARITY_FAILED") && stderr_ver.contains("version_mismatch"),
        "expected version_mismatch diagnostic, got:\n{stderr_ver}"
    );
}
