#!/usr/bin/env bash
# Automated Release Archive CLI Subcommand-Surface Parity Gate (#2849).
#
# Extracts a built release archive (or inspects a direct binary), verifies:
#   1. `decapod --version` matches expected/reference semver
#   2. `decapod capabilities --format json` returns valid capability schema
#      (and exact subsystem/capability parity when `--reference-binary` is given)
#   3. Every required & source-declared public top-level subcommand appears in
#      `decapod --help` and exits 0 on `decapod <subcommand> --help`
#
# Fails closed (`RELEASE_CLI_PARITY_FAILED`) before release upload if any target
# archive omits expected commands, is feature-stripped, or diverges in schema.
set -euo pipefail
umask 077

usage() {
  cat <<'EOF'
Usage: verify_release_cli_parity.sh [OPTIONS]

Required (exactly one):
  --archive <path>            Release archive (.tar.xz, .tar.gz, .tgz, .tar, .zip)
  --binary <path>             Direct path to an executable decapod binary

Optional:
  --expected-version <ver>    Expected semver (with or without leading 'v')
  --cargo-toml <path>         Read expected semver from [package].version
  --source-cli <path>         Parse public top-level subcommands from src/decapod/cli.rs
  --reference-binary <path>   Compare --version, --help subcommands, and capabilities JSON
  --require-subcommand <cmd>  Require a specific top-level subcommand (repeatable)
  --target <triple>           Target triple label for diagnostics/receipt
  --docker-image <image>      Execute extracted binary inside container image (e.g. debian:bookworm-slim)
  --docker-platform <plat>    Container platform for --docker-image (e.g. linux/amd64, linux/arm64)
  --json-out <path>           Write structured decapod.release-cli-parity.v1 receipt
  -h, --help                  Show this help
EOF
}

ARCHIVE=""
BINARY=""
EXPECTED_VERSION=""
CARGO_TOML=""
SOURCE_CLI=""
REFERENCE_BINARY=""
TARGET_LABEL=""
DOCKER_IMAGE=""
DOCKER_PLATFORM=""
JSON_OUT=""
EXTRA_SUBCOMMANDS=()

while [ "$#" -gt 0 ]; do
  case "$1" in
    --archive)
      ARCHIVE="${2:?--archive requires a path}"
      shift 2
      ;;
    --binary)
      BINARY="${2:?--binary requires a path}"
      shift 2
      ;;
    --expected-version)
      EXPECTED_VERSION="${2:?--expected-version requires a version}"
      shift 2
      ;;
    --cargo-toml)
      CARGO_TOML="${2:?--cargo-toml requires a path}"
      shift 2
      ;;
    --source-cli)
      SOURCE_CLI="${2:?--source-cli requires a path}"
      shift 2
      ;;
    --reference-binary)
      REFERENCE_BINARY="${2:?--reference-binary requires a path}"
      shift 2
      ;;
    --require-subcommand)
      EXTRA_SUBCOMMANDS+=("${2:?--require-subcommand requires a name}")
      shift 2
      ;;
    --target)
      TARGET_LABEL="${2:?--target requires a triple}"
      shift 2
      ;;
    --docker-image)
      DOCKER_IMAGE="${2:?--docker-image requires an image}"
      shift 2
      ;;
    --docker-platform)
      DOCKER_PLATFORM="${2:?--docker-platform requires a platform}"
      shift 2
      ;;
    --json-out)
      JSON_OUT="${2:?--json-out requires a path}"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "RELEASE_CLI_PARITY_FAILED: unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [ -n "$ARCHIVE" ] && [ -n "$BINARY" ]; then
  echo "RELEASE_CLI_PARITY_FAILED: specify exactly one of --archive or --binary" >&2
  exit 2
fi
if [ -z "$ARCHIVE" ] && [ -z "$BINARY" ]; then
  echo "RELEASE_CLI_PARITY_FAILED: one of --archive or --binary is required" >&2
  exit 2
fi
if ! command -v python3 >/dev/null 2>&1; then
  echo "RELEASE_CLI_PARITY_FAILED: python3 is required on the verification host" >&2
  exit 2
fi

SCRATCH="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/decapod-cli-parity.XXXXXX")"
trap 'rm -rf -- "$SCRATCH"' EXIT

EXTRACT_DIR="$SCRATCH/extract"
PROBE_CWD="$SCRATCH/probe-cwd"
OUT_DIR="$SCRATCH/out"
mkdir -p "$EXTRACT_DIR" "$PROBE_CWD" "$OUT_DIR"

CANDIDATE_BIN=""
CANDIDATE_REL=""

if [ -n "$ARCHIVE" ]; then
  if [ ! -f "$ARCHIVE" ]; then
    echo "RELEASE_CLI_PARITY_FAILED: archive does not exist: $ARCHIVE" >&2
    exit 1
  fi
  # Verify the supplied archive directly. Never follow a path from a checksum record.
  if [ -n "$CARGO_TOML" ] && [ -n "$TARGET_LABEL" ] && [ ! -s "$ARCHIVE.sha256" ]; then
    echo "RELEASE_CLI_PARITY_FAILED: missing release checksum for $ARCHIVE" >&2
    exit 1
  fi
  if [ -e "$ARCHIVE.sha256" ]; then
    python3 - "$ARCHIVE" <<'PY'
import hashlib
import sys

archive = sys.argv[1]
with open(archive + ".sha256", "rb") as checksum:
    fields = checksum.readline(4096).split()
digest = hashlib.sha256()
with open(archive, "rb") as source:
    for block in iter(lambda: source.read(1024 * 1024), b""):
        digest.update(block)
if not fields or fields[0] != digest.hexdigest().encode():
    sys.exit(f"RELEASE_CLI_PARITY_FAILED: checksum mismatch for {archive}")
PY
  fi
  case "$ARCHIVE" in
    *.tar.xz|*.txz|*.tar.gz|*.tgz|*.tar)
      tar -xf "$ARCHIVE" -C "$EXTRACT_DIR"
      ;;
    *.zip)
      if command -v unzip >/dev/null 2>&1; then
        unzip -q "$ARCHIVE" -d "$EXTRACT_DIR"
      else
        python3 - "$ARCHIVE" "$EXTRACT_DIR" <<'PY'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "r") as zf:
    zf.extractall(sys.argv[2])
PY
      fi
      ;;
    *)
      echo "RELEASE_CLI_PARITY_FAILED: unsupported archive extension: $ARCHIVE" >&2
      exit 1
      ;;
  esac
  CANDIDATE_BIN="$(find "$EXTRACT_DIR" -maxdepth 3 -type f -name decapod | head -n 1 || true)"
  if [ -z "$CANDIDATE_BIN" ]; then
    echo "RELEASE_CLI_PARITY_FAILED: extracted archive $ARCHIVE contains no 'decapod' binary" >&2
    exit 1
  fi
  chmod +x "$CANDIDATE_BIN" 2>/dev/null || true
  if [ ! -x "$CANDIDATE_BIN" ]; then
    echo "RELEASE_CLI_PARITY_FAILED: extracted binary is not executable: $CANDIDATE_BIN" >&2
    exit 1
  fi
  CANDIDATE_REL="${CANDIDATE_BIN#"$EXTRACT_DIR"/}"
else
  if [ ! -f "$BINARY" ] || [ ! -x "$BINARY" ]; then
    echo "RELEASE_CLI_PARITY_FAILED: binary missing or not executable: $BINARY" >&2
    exit 1
  fi
  cp "$BINARY" "$EXTRACT_DIR/decapod"
  chmod +x "$EXTRACT_DIR/decapod"
  CANDIDATE_BIN="$EXTRACT_DIR/decapod"
  CANDIDATE_REL="decapod"
fi

if [ -n "$REFERENCE_BINARY" ]; then
  if [ ! -f "$REFERENCE_BINARY" ] || [ ! -x "$REFERENCE_BINARY" ]; then
    echo "RELEASE_CLI_PARITY_FAILED: reference binary missing or not executable: $REFERENCE_BINARY" >&2
    exit 1
  fi
fi

# Collect required subcommands + expected version in a deterministic manifest file.
EXTRA_CSV=""
if [ "${#EXTRA_SUBCOMMANDS[@]}" -gt 0 ]; then
  for sub in "${EXTRA_SUBCOMMANDS[@]}"; do
    if [ -n "$EXTRA_CSV" ]; then
      EXTRA_CSV="${EXTRA_CSV},${sub}"
    else
      EXTRA_CSV="${sub}"
    fi
  done
fi

python3 - "$CARGO_TOML" "$SOURCE_CLI" "$REFERENCE_BINARY" "$EXPECTED_VERSION" "$EXTRA_CSV" "$OUT_DIR" "$PROBE_CWD" <<'PY'
import json
import os
import re
import subprocess
import sys
from pathlib import Path

cargo_toml, source_cli, ref_bin, expected_ver, extra_csv, out_dir, probe_cwd = sys.argv[1:8]
out = Path(out_dir)

# Baseline core subcommands guaranteed across all Decapod releases.
required = {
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
}

env_extra = os.environ.get("RELEASE_CLI_PARITY_REQUIRED_SUBCOMMANDS", "")
for raw in (extra_csv, env_extra):
    for item in re.split(r"[,\s]+", raw.strip()):
        if item:
            required.add(item)

if cargo_toml:
    p = Path(cargo_toml)
    if not p.is_file():
        print(f"RELEASE_CLI_PARITY_FAILED: --cargo-toml not found: {cargo_toml}", file=sys.stderr)
        sys.exit(1)
    in_pkg = False
    found_ver = ""
    for line in p.read_text(encoding="utf-8").splitlines():
        stripped = line.strip()
        if stripped.startswith("["):
            in_pkg = (stripped == "[package]")
            continue
        if in_pkg:
            m = re.match(r'^version\s*=\s*"([^"]+)"', stripped)
            if m:
                found_ver = m.group(1).strip()
                break
    if not found_ver:
        print(f"RELEASE_CLI_PARITY_FAILED: failed to parse [package].version from {cargo_toml}", file=sys.stderr)
        sys.exit(1)
    if not expected_ver:
        expected_ver = found_ver

if expected_ver.startswith("v"):
    expected_ver = expected_ver[1:]

if source_cli:
    p = Path(source_cli)
    if not p.is_file():
        print(f"RELEASE_CLI_PARITY_FAILED: --source-cli not found: {source_cli}", file=sys.stderr)
        sys.exit(1)
    text = p.read_text(encoding="utf-8")
    m = re.search(r"pub\(crate\)\s+enum\s+Command\s*\{(.*?)\n\}", text, re.DOTALL)
    if not m:
        print(f"RELEASE_CLI_PARITY_FAILED: could not locate pub(crate) enum Command in {source_cli}", file=sys.stderr)
        sys.exit(1)
    body = m.group(1)
    source_cmds = []
    for attr in re.finditer(r"#\[clap\(([^)]*)\)\]", body):
        inside = attr.group(1)
        if re.search(r"\bhide\s*=\s*true\b", inside):
            continue
        nm = re.search(r'\bname\s*=\s*"([^"]+)"', inside)
        if nm:
            source_cmds.append(nm.group(1))
    if not source_cmds:
        print(f"RELEASE_CLI_PARITY_FAILED: parsed zero top-level subcommands from {source_cli}", file=sys.stderr)
        sys.exit(1)
    required.update(source_cmds)

def parse_help_commands(help_text: str) -> list[str]:
    cmds = []
    in_commands = False
    for line in help_text.splitlines():
        if line.strip() == "Commands:":
            in_commands = True
            continue
        if in_commands:
            if not line.strip():
                break
            if not line.startswith("  "):
                break
            m = re.match(r"^\s{2}([a-zA-Z0-9][a-zA-Z0-9_-]*)\b", line)
            if m and m.group(1) != "help":
                cmds.append(m.group(1))
    return sorted(set(cmds))

ref_data = None
if ref_bin:
    def run_ref(args: list[str]) -> str:
        proc = subprocess.run(
            [ref_bin, *args],
            cwd=probe_cwd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=30,
        )
        if proc.returncode != 0:
            print(
                f"RELEASE_CLI_PARITY_FAILED: reference binary `{ref_bin} {' '.join(args)}` exited {proc.returncode}: {proc.stderr.strip()}",
                file=sys.stderr,
            )
            sys.exit(1)
        return proc.stdout

    ref_ver = run_ref(["--version"]).strip()
    ref_help = run_ref(["--help"])
    ref_caps_raw = run_ref(["capabilities", "--format", "json"])
    try:
        ref_caps = json.loads(ref_caps_raw)
    except Exception as exc:
        print(f"RELEASE_CLI_PARITY_FAILED: reference binary capabilities JSON invalid: {exc}", file=sys.stderr)
        sys.exit(1)
    ref_cmds = parse_help_commands(ref_help)
    required.update(ref_cmds)
    ref_data = {
        "version_line": ref_ver,
        "commands": ref_cmds,
        "capabilities": ref_caps,
    }

(out / "expected_version.txt").write_text(expected_ver, encoding="utf-8")
(out / "required_subcommands.txt").write_text(
    "\n".join(sorted(required)) + "\n", encoding="utf-8"
)
if ref_data is not None:
    (out / "reference.json").write_text(json.dumps(ref_data), encoding="utf-8")
PY

# Probe the extracted release binary (either natively or inside a single Docker container).
PROBE_SCRIPT="$SCRATCH/run_probe.sh"
cat >"$PROBE_SCRIPT" <<'EOF'
#!/usr/bin/env bash
set -uo pipefail
BIN="$1"
REQ_FILE="$2"
OUT="$3"
WORK="$4"
mkdir -p "$OUT/subcmds" "$WORK"
cd "$WORK"

"$BIN" --version >"$OUT/version.stdout" 2>"$OUT/version.stderr"
printf '%s\n' "$?" >"$OUT/version.rc"

"$BIN" --help >"$OUT/help.stdout" 2>"$OUT/help.stderr"
printf '%s\n' "$?" >"$OUT/help.rc"

"$BIN" capabilities --format json >"$OUT/capabilities.stdout" 2>"$OUT/capabilities.stderr"
printf '%s\n' "$?" >"$OUT/capabilities.rc"

batch=0
while IFS= read -r cmd; do
  [ -n "$cmd" ] || continue
  (
    "$BIN" "$cmd" --help >"$OUT/subcmds/${cmd}.stdout" 2>"$OUT/subcmds/${cmd}.stderr"
    printf '%s\n' "$?" >"$OUT/subcmds/${cmd}.rc"
  ) &
  batch=$((batch + 1))
  if [ $((batch % 4)) -eq 0 ]; then
    wait
  fi
done <"$REQ_FILE"
wait
EOF
chmod +x "$PROBE_SCRIPT"

if [ -n "$DOCKER_IMAGE" ]; then
  if ! command -v docker >/dev/null 2>&1; then
    echo "RELEASE_CLI_PARITY_FAILED: --docker-image requested but docker is not available" >&2
    exit 1
  fi
  DOCKER_ARGS=(run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp)
  if [ -n "$DOCKER_PLATFORM" ]; then
    DOCKER_ARGS+=(--platform "$DOCKER_PLATFORM")
  fi
  docker "${DOCKER_ARGS[@]}" \
    -v "$EXTRACT_DIR:/probe:ro" \
    -v "$OUT_DIR:/out:rw" \
    -v "$PROBE_SCRIPT:/run_probe.sh:ro" \
    "$DOCKER_IMAGE" \
    bash /run_probe.sh "/probe/$CANDIDATE_REL" "/out/required_subcommands.txt" "/out" "/tmp/decapod-probe-cwd"
else
  bash "$PROBE_SCRIPT" "$CANDIDATE_BIN" "$OUT_DIR/required_subcommands.txt" "$OUT_DIR" "$PROBE_CWD"
fi

# Verify all collected probe outputs fail-closed and emit optional receipt.
python3 - "$OUT_DIR" "$TARGET_LABEL" "$JSON_OUT" <<'PY'
import json
import re
import sys
from pathlib import Path

out = Path(sys.argv[1])
target_label = sys.argv[2]
json_out = sys.argv[3]

expected_ver = (out / "expected_version.txt").read_text(encoding="utf-8").strip()
required_cmds = [
    line.strip()
    for line in (out / "required_subcommands.txt").read_text(encoding="utf-8").splitlines()
    if line.strip()
]
ref_path = out / "reference.json"
ref_data = json.loads(ref_path.read_text(encoding="utf-8")) if ref_path.is_file() else None

errors = []
missing_subcommands = []
failed_subcommands = {}

def read_probe(name: str) -> tuple[int, str, str]:
    rc = int((out / f"{name}.rc").read_text(encoding="utf-8").strip())
    so = (out / f"{name}.stdout").read_text(encoding="utf-8", errors="replace")
    se = (out / f"{name}.stderr").read_text(encoding="utf-8", errors="replace")
    return rc, so, se

# 1. --version
ver_rc, ver_out, ver_err = read_probe("version")
ver_line = ver_out.strip()
observed_ver = ""
if ver_rc != 0:
    errors.append(f"version_exit_nonzero: `decapod --version` exited {ver_rc}: {ver_err.strip()}")
else:
    m = re.match(r"^decapod\s+([0-9]+\.[0-9]+\.[0-9]+[^\s]*)$", ver_line)
    if not m:
        errors.append(f"version_format_invalid: unexpected `--version` output: {ver_line!r}")
    else:
        observed_ver = m.group(1)
        if expected_ver and observed_ver != expected_ver:
            errors.append(
                f"version_mismatch: release binary reports {observed_ver!r}, expected {expected_ver!r}"
            )
        if ref_data and ver_line != ref_data["version_line"]:
            errors.append(
                f"reference_version_mismatch: release binary {ver_line!r} != reference {ref_data['version_line']!r}"
            )

# 2. --help top-level subcommands
help_rc, help_out, help_err = read_probe("help")
advertised_cmds = set()
if help_rc != 0:
    errors.append(f"help_exit_nonzero: `decapod --help` exited {help_rc}: {help_err.strip()}")
else:
    in_commands = False
    for line in help_out.splitlines():
        if line.strip() == "Commands:":
            in_commands = True
            continue
        if in_commands:
            if not line.strip() or not line.startswith("  "):
                break
            m = re.match(r"^\s{2}([a-zA-Z0-9][a-zA-Z0-9_-]*)\b", line)
            if m and m.group(1) != "help":
                advertised_cmds.add(m.group(1))

# 3. capabilities --format json
caps_rc, caps_out, caps_err = read_probe("capabilities")
caps_count = 0
subsystems_count = 0
if caps_rc != 0:
    errors.append(
        f"capabilities_exit_nonzero: `decapod capabilities --format json` exited {caps_rc}: {caps_err.strip()}"
    )
else:
    try:
        caps = json.loads(caps_out)
    except Exception as exc:
        errors.append(f"capabilities_invalid_json: {exc}")
        caps = None
    if isinstance(caps, dict):
        cap_ver = caps.get("version")
        if not isinstance(cap_ver, str) or not cap_ver.strip():
            errors.append("capabilities_missing_version: capabilities JSON lacks non-empty string 'version'")
        elif expected_ver and cap_ver != expected_ver:
            errors.append(
                f"capabilities_version_mismatch: capabilities.version={cap_ver!r} != expected {expected_ver!r}"
            )
        subs = caps.get("subsystems")
        cap_list = caps.get("capabilities")
        if not isinstance(subs, list) or not subs:
            errors.append("capabilities_missing_subsystems: capabilities JSON lacks non-empty 'subsystems' list")
        else:
            subsystems_count = len(subs)
        if not isinstance(cap_list, list) or not cap_list:
            errors.append("capabilities_missing_capabilities: capabilities JSON lacks non-empty 'capabilities' list")
        else:
            caps_count = len(cap_list)

        if ref_data is not None:
            ref_caps = ref_data["capabilities"]
            ref_sub_names = {
                s.get("name") for s in ref_caps.get("subsystems", []) if isinstance(s, dict) and s.get("name")
            }
            cand_sub_names = {
                s.get("name") for s in (subs or []) if isinstance(s, dict) and s.get("name")
            }
            missing_subs = sorted(ref_sub_names - cand_sub_names)
            if missing_subs:
                errors.append(
                    f"capabilities_subsystem_parity_mismatch: release archive omits subsystems {missing_subs}"
                )

            def cap_id(item):
                if isinstance(item, dict):
                    return item.get("name") or item.get("id") or item.get("command") or json.dumps(item, sort_keys=True)
                return str(item)

            ref_cap_ids = {cap_id(c) for c in ref_caps.get("capabilities", [])}
            cand_cap_ids = {cap_id(c) for c in (cap_list or [])}
            missing_caps = sorted(ref_cap_ids - cand_cap_ids)
            if missing_caps:
                preview = missing_caps[:12]
                errors.append(
                    f"capabilities_parity_mismatch: release archive omits {len(missing_caps)} capability entries vs CI reference (sample: {preview})"
                )
    elif caps is not None:
        errors.append("capabilities_not_object: capabilities JSON root must be an object")

# 4. Per-subcommand --help checks
sub_dir = out / "subcmds"
for cmd in required_cmds:
    rc_file = sub_dir / f"{cmd}.rc"
    so_file = sub_dir / f"{cmd}.stdout"
    se_file = sub_dir / f"{cmd}.stderr"
    if not rc_file.is_file():
        missing_subcommands.append(cmd)
        failed_subcommands[cmd] = "probe_missing"
        continue
    rc = int(rc_file.read_text(encoding="utf-8").strip())
    so = so_file.read_text(encoding="utf-8", errors="replace").strip()
    se = se_file.read_text(encoding="utf-8", errors="replace").strip()
    in_help = cmd in advertised_cmds
    if rc != 0 or not so or not in_help:
        missing_subcommands.append(cmd)
        detail = []
        if not in_help:
            detail.append("absent_from_top_level_help")
        if rc != 0:
            detail.append(f"exit={rc}")
        if not so:
            detail.append("empty_help_output")
        if se:
            detail.append(f"stderr={se.splitlines()[0][:160]}")
        failed_subcommands[cmd] = "; ".join(detail)

if missing_subcommands:
    errors.append(
        f"missing_subcommands: {missing_subcommands} (details: {failed_subcommands})"
    )

receipt = {
    "schema": "decapod.release-cli-parity.v1",
    "status": "pass" if not errors else "fail",
    "target": target_label or "local",
    "observed_version": observed_ver,
    "expected_version": expected_ver or None,
    "checked_subcommands_count": len(required_cmds),
    "checked_subcommands": required_cmds,
    "missing_subcommands": missing_subcommands,
    "capabilities_count": caps_count,
    "subsystems_count": subsystems_count,
    "reference_compared": ref_data is not None,
    "errors": errors,
}
if json_out:
    Path(json_out).write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")

if errors:
    for err in errors:
        print(f"RELEASE_CLI_PARITY_FAILED: {err}", file=sys.stderr)
    sys.exit(1)

print(
    f"PASS: release CLI parity verified ({target_label or 'local'}, "
    f"version={observed_ver}, subcommands={len(required_cmds)}, "
    f"capabilities={caps_count}, subsystems={subsystems_count})"
)
PY
