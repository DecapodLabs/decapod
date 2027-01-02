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
    let manifest = repo_root().join("Cargo.toml");
    let missing = run_parity(&[
        "--archive",
        archive_xz.to_str().unwrap(),
        "--cargo-toml",
        manifest.to_str().unwrap(),
        "--target",
        "test-native-xz",
    ]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("missing release checksum"));
    let checksum = archive_xz.with_extension("xz.sha256");
    fs::write(
        &checksum,
        format!("{} *decapod-test-target.tar.xz\n", "0".repeat(64)),
    )
    .unwrap();
    let rejected = run_parity(&[
        "--archive",
        archive_xz.to_str().unwrap(),
        "--expected-version",
        expected_ver,
    ]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("checksum mismatch"));
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(fs::read(&archive_xz).unwrap());
    fs::write(
        checksum,
        format!("{digest:x} *decapod-test-target.tar.xz\n"),
    )
    .unwrap();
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

#[test]
fn docker_mode_runs_as_caller_uid_gid_and_cleans_up_scratch_2910() {
    let temp = TempDir::new().unwrap();
    let runner_temp = temp.path().join("runner-temp");
    fs::create_dir_all(&runner_temp).unwrap();

    // Ensure TempDir cleanup succeeds even when reproducing the RED state
    // (where mock docker marks `$OUT_DIR/subcmds` 0500 to simulate root-owned files).
    struct WritableGuard(PathBuf);
    impl Drop for WritableGuard {
        fn drop(&mut self) {
            let _ = Command::new("chmod")
                .args(["-R", "u+w"])
                .arg(&self.0)
                .status();
        }
    }
    let _guard = WritableGuard(runner_temp.clone());

    let uid = String::from_utf8(Command::new("id").arg("-u").output().expect("id -u").stdout)
        .unwrap()
        .trim()
        .to_string();
    let gid = String::from_utf8(Command::new("id").arg("-g").output().expect("id -g").stdout)
        .unwrap()
        .trim()
        .to_string();
    let expected_user = format!("{uid}:{gid}");

    let mock_bin_dir = temp.path().join("mock-bin");
    fs::create_dir_all(&mock_bin_dir).unwrap();
    let args_log = temp.path().join("docker-args.log");
    let mock_work = temp.path().join("container-work");
    fs::create_dir_all(&mock_work).unwrap();

    let mock_docker = mock_bin_dir.join("docker");
    let mock_docker_script = format!(
        r#"#!/usr/bin/env bash
set -euo pipefail
ARGS_LOG="{args_log}"
EXPECTED_USER="{expected_user}"
MOCK_WORK="{mock_work}"

printf '%s\n' "$@" > "$ARGS_LOG"

subcmd="${{1:-}}"
if [ "$subcmd" != "run" ]; then
  echo "mock docker: unexpected subcommand: $subcmd" >&2
  exit 99
fi
shift

USER_ARG=""
HOME_ENV=""
EXTRACT_HOST=""
OUT_HOST=""
PROBE_SCRIPT_HOST=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --rm)
      shift
      ;;
    --user)
      USER_ARG="${{2:-}}"
      shift 2
      ;;
    --user=*)
      USER_ARG="${{1#--user=}}"
      shift
      ;;
    -e)
      case "${{2:-}}" in
        HOME=*) HOME_ENV="${{2#HOME=}}" ;;
      esac
      shift 2
      ;;
    --platform)
      shift 2
      ;;
    -v)
      spec="${{2:-}}"
      host_path="${{spec%%:*}}"
      rest="${{spec#*:}}"
      cont_path="${{rest%%:*}}"
      case "$cont_path" in
        /probe) EXTRACT_HOST="$host_path" ;;
        /out) OUT_HOST="$host_path" ;;
        /run_probe.sh) PROBE_SCRIPT_HOST="$host_path" ;;
      esac
      shift 2
      ;;
    -*)
      shift
      ;;
    *)
      # Image name reached; remaining args are the container command.
      shift
      break
      ;;
  esac
done

# Expected inner command: bash /run_probe.sh /probe/<rel> /out/required_subcommands.txt /out /tmp/decapod-probe-cwd
if [ "${{1:-}}" != "bash" ] || [ "${{2:-}}" != "/run_probe.sh" ]; then
  echo "mock docker: unexpected container command: $*" >&2
  exit 98
fi
CONT_BIN="${{3:?}}"
CONT_REQ="${{4:?}}"
HOST_BIN="${{EXTRACT_HOST}}/${{CONT_BIN#/probe/}}"
HOST_REQ="${{OUT_HOST}}/${{CONT_REQ#/out/}}"

HOME="${{HOME_ENV:-$HOME}}" bash "$PROBE_SCRIPT_HOST" "$HOST_BIN" "$HOST_REQ" "$OUT_HOST" "$MOCK_WORK/probe-cwd"

# Reproduce Linux #2910 root-owned container artifact failure when --user <uid>:<gid> is omitted:
# removing write permission from `$OUT_HOST/subcmds` blocks unprivileged `rm -rf "$SCRATCH"` in EXIT trap.
if [ "$USER_ARG" != "$EXPECTED_USER" ]; then
  chmod 0500 "$OUT_HOST/subcmds"
fi
"#,
        args_log = args_log.display(),
        expected_user = expected_user,
        mock_work = mock_work.display(),
    );
    fs::write(&mock_docker, mock_docker_script).unwrap();
    fs::set_permissions(&mock_docker, fs::Permissions::from_mode(0o755)).unwrap();

    let full_cmds = &[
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
    let caps = r#"{"version":"0.209.0","subsystems":[{"name":"todo"},{"name":"workspace"}],"capabilities":[{"name":"todo.add"},{"name":"validate"}]}"#;
    let mock_decapod = temp.path().join("mock-decapod-linux");
    write_mock_decapod(&mock_decapod, "0.209.0", full_cmds, caps);
    let archive = pack_tar_archive(&temp, "decapod-aarch64-linux.tar.xz", &mock_decapod, true);
    let receipt_path = temp.path().join("docker-parity.receipt.json");

    let orig_path = std::env::var("PATH").unwrap_or_default();
    let test_path = format!("{}:{orig_path}", mock_bin_dir.display());

    // 1. Positive regression (#2910): `--docker-image` passes `--user <uid>:<gid>` and `-e HOME=/tmp`,
    // succeeds with exit 0, emits a passing receipt, and leaves zero undeleted scratch directories.
    let out = Command::new("bash")
        .arg(parity_script())
        .env("PATH", &test_path)
        .env("RUNNER_TEMP", &runner_temp)
        .args([
            "--archive",
            archive.to_str().unwrap(),
            "--expected-version",
            "0.209.0",
            "--docker-image",
            "debian:bookworm-slim",
            "--docker-platform",
            "linux/arm64",
            "--target",
            "aarch64-unknown-linux-gnu",
            "--json-out",
            receipt_path.to_str().unwrap(),
        ])
        .output()
        .expect("execute verify_release_cli_parity.sh in docker mode");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "docker-mode parity gate must exit 0 and clean up $SCRATCH cleanly (#2910):\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("PASS: release CLI parity verified (aarch64-unknown-linux-gnu"),
        "expected PASS banner, got:\n{stdout}"
    );

    let recorded_args: Vec<String> = fs::read_to_string(&args_log)
        .expect("mock docker must record args")
        .lines()
        .map(str::to_string)
        .collect();
    let user_idx = recorded_args
        .iter()
        .position(|arg| arg == "--user")
        .expect("docker run must pass --user <uid>:<gid> (#2910)");
    assert_eq!(
        recorded_args.get(user_idx + 1).map(String::as_str),
        Some(expected_user.as_str()),
        "docker --user must match host caller uid:gid; args={recorded_args:?}"
    );
    assert!(
        recorded_args
            .windows(2)
            .any(|pair| pair[0] == "-e" && pair[1] == "HOME=/tmp"),
        "docker run must pass -e HOME=/tmp for numeric UID execution; args={recorded_args:?}"
    );
    assert!(
        recorded_args
            .windows(2)
            .any(|pair| pair[0] == "--platform" && pair[1] == "linux/arm64"),
        "docker run must preserve --platform linux/arm64; args={recorded_args:?}"
    );

    let leftover: Vec<PathBuf> = fs::read_dir(&runner_temp)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert!(
        leftover.is_empty(),
        "EXIT trap must remove $SCRATCH completely without leftover files: {leftover:?}"
    );

    let receipt: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&receipt_path).unwrap()).unwrap();
    assert_eq!(receipt["status"], "pass");
    assert_eq!(receipt["observed_version"], "0.209.0");

    // 2. Negative control: running container as host UID:GID must still fail closed on stripped CLI
    // AND still clean up `$SCRATCH` cleanly on failure exit.
    let stripped_bin = temp.path().join("mock-decapod-linux-stripped");
    write_mock_decapod(
        &stripped_bin,
        "0.209.0",
        &["govern", "workspace", "validate", "capabilities", "todo"],
        caps,
    );
    let stripped_archive =
        pack_tar_archive(&temp, "decapod-stripped-linux.tar.xz", &stripped_bin, true);
    let neg = Command::new("bash")
        .arg(parity_script())
        .env("PATH", &test_path)
        .env("RUNNER_TEMP", &runner_temp)
        .args([
            "--archive",
            stripped_archive.to_str().unwrap(),
            "--expected-version",
            "0.209.0",
            "--docker-image",
            "debian:bookworm-slim",
            "--target",
            "x86_64-unknown-linux-gnu",
        ])
        .output()
        .expect("execute docker-mode negative control");
    let neg_stderr = String::from_utf8_lossy(&neg.stderr);
    assert!(
        !neg.status.success(),
        "stripped binary under docker mode must still fail closed"
    );
    assert!(
        neg_stderr.contains("RELEASE_CLI_PARITY_FAILED"),
        "expected RELEASE_CLI_PARITY_FAILED, got:\n{neg_stderr}"
    );
    let leftover_after_fail: Vec<PathBuf> = fs::read_dir(&runner_temp)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert!(
        leftover_after_fail.is_empty(),
        "EXIT trap must still remove $SCRATCH cleanly after parity failure: {leftover_after_fail:?}"
    );
}
