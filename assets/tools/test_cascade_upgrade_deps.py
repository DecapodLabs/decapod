#!/usr/bin/env python3
"""Unit tests for assets/tools/cascade-upgrade-deps.py and active v2 cascade workflows.

Run via:
  python3 -m unittest discover -s assets/tools -p 'test_*.py' -v
"""
from __future__ import annotations

import ast
import hashlib
import importlib.util
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPT_PATH = REPO_ROOT / "assets" / "tools" / "cascade-upgrade-deps.py"
CARGO_TOML_SRC = REPO_ROOT / "Cargo.toml"
CARGO_LOCK_SRC = REPO_ROOT / "Cargo.lock"
POLICY_TEST_SRC = REPO_ROOT / "tests" / "release_dependency_policy.rs"
INTERFACES_SPEC_SRC = REPO_ROOT / ".decapod" / "managed" / "specs" / "INTERFACES.md"

CASCADE_UPGRADE_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "cascade-upgrade.yml"
EMIT_CASCADE_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "emit-release-cascade.yml"
CASCADE_UPGRADE_FIXTURE = REPO_ROOT / "tests" / "fixtures" / "cascade-upgrade.yml"
EMIT_CASCADE_FIXTURE = REPO_ROOT / "tests" / "fixtures" / "emit-release-cascade.yml"
EXPECTED_EMIT_DIGEST = "sha256:402ef1040204d41933a84e4a0e85dde6bf9a74514b9086685ede3ab49727b14d"
EXPECTED_UPGRADE_DIGEST = "sha256:4c1d9b62fbc7cebea1b6aaebb9bd27e5edc5d4001049a318e7311db171c8dc38"


def _load_module():
    spec = importlib.util.spec_from_file_location("decapod_cascade_upgrade_deps", SCRIPT_PATH)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


cascade = _load_module()


def _make_fixture(
    *,
    memoria_ver: str = "0.2.0",
    dactyl_ver: str = "0.29.0",
    dactyl_latest_ver: Optional[str] = None,
    dactyl_dep_req: Optional[str] = None,
    omit_dactyl_dep: bool = False,
    memoria_ai_ver: Optional[str] = None,
    memoria_core_crates_ver: Optional[str] = None,
    omit_dactyl_release: bool = False,
    dactyl_release_draft: bool = False,
    dactyl_release_prerelease: bool = False,
    dactyl_crates_published: bool = True,
    dactyl_yanked: bool = False,
    omit_memoria_release: bool = False,
) -> Dict[str, Any]:
    latest_dactyl = dactyl_latest_ver or dactyl_ver

    dactyl_releases: List[Dict[str, Any]] = [
        {
            "tag_name": f"v{latest_dactyl}-rc.1",
            "draft": False,
            "prerelease": True,
            "published_at": "2026-12-24T00:00:00Z",
        },
        {
            "tag_name": "v9.9.9",
            "draft": True,
            "prerelease": False,
            "published_at": "2026-12-25T00:00:00Z",
        },
    ]
    if not omit_dactyl_release:
        dactyl_releases.append(
            {
                "tag_name": f"v{dactyl_ver}",
                "draft": dactyl_release_draft,
                "prerelease": dactyl_release_prerelease,
                "published_at": "2026-12-25T01:00:00Z",
            }
        )
    if latest_dactyl != dactyl_ver:
        dactyl_releases.append(
            {
                "tag_name": f"v{latest_dactyl}",
                "draft": False,
                "prerelease": False,
                "published_at": "2026-12-26T01:00:00Z",
            }
        )

    memoria_releases: List[Dict[str, Any]] = [
        {
            "tag_name": f"v{memoria_ver}-beta.1",
            "draft": False,
            "prerelease": True,
            "published_at": "2026-12-24T00:00:00Z",
        }
    ]
    if not omit_memoria_release:
        memoria_releases.append(
            {
                "tag_name": f"v{memoria_ver}",
                "draft": False,
                "prerelease": False,
                "published_at": "2026-12-25T02:00:00Z",
            }
        )

    dactyl_versions: Dict[str, Dict[str, Any]] = {}
    if dactyl_crates_published:
        dactyl_versions[dactyl_ver] = {"num": dactyl_ver, "yanked": dactyl_yanked}
    if latest_dactyl != dactyl_ver:
        dactyl_versions[latest_dactyl] = {"num": latest_dactyl, "yanked": False}

    deps: List[Dict[str, Any]] = [
        {"crate_id": "serde", "req": "^1", "kind": "normal"},
        {"crate_id": "serde_json", "req": "^1", "kind": "normal"},
    ]
    if not omit_dactyl_dep:
        deps.append(
            {
                "crate_id": "dactyl-db",
                "req": f"={dactyl_ver}" if dactyl_dep_req is None else dactyl_dep_req,
                "kind": "normal",
            }
        )

    return {
        "releases": {
            "DecapodLabs/dactyl": dactyl_releases,
            "DecapodLabs/memoria": memoria_releases,
        },
        "crates": {
            "dactyl-db": latest_dactyl if dactyl_crates_published or latest_dactyl != dactyl_ver else None,
            "memoria-core": (
                memoria_ver if memoria_core_crates_ver is None else memoria_core_crates_ver
            ),
            "memoria-ai": memoria_ver if memoria_ai_ver is None else memoria_ai_ver,
        },
        "crate_versions": {
            "dactyl-db": dactyl_versions,
            "memoria-core": {
                (memoria_ver if memoria_core_crates_ver is None else memoria_core_crates_ver): {
                    "num": (
                        memoria_ver if memoria_core_crates_ver is None else memoria_core_crates_ver
                    ),
                    "yanked": False,
                }
            },
            "memoria-ai": {
                (memoria_ver if memoria_ai_ver is None else memoria_ai_ver): {
                    "num": (memoria_ver if memoria_ai_ver is None else memoria_ai_ver),
                    "yanked": False,
                }
            },
        },
        "dependencies": {
            f"memoria-core@{memoria_ver}": deps,
        },
    }


def _copy_workspace_files(
    tmp_dir: Path, *, include_bazel_lock: bool = False, include_interfaces: bool = True
) -> Tuple[Path, Path, Path, Path, Path]:
    cargo_toml = tmp_dir / "Cargo.toml"
    cargo_lock = tmp_dir / "Cargo.lock"
    tests_dir = tmp_dir / "tests"
    tests_dir.mkdir(parents=True, exist_ok=True)
    policy_test = tests_dir / "release_dependency_policy.rs"
    bazel_lock = tmp_dir / "MODULE.bazel.lock"
    specs_dir = tmp_dir / ".decapod" / "managed" / "specs"
    specs_dir.mkdir(parents=True, exist_ok=True)
    interfaces_spec = specs_dir / "INTERFACES.md"

    shutil.copy2(CARGO_TOML_SRC, cargo_toml)
    shutil.copy2(CARGO_LOCK_SRC, cargo_lock)
    shutil.copy2(POLICY_TEST_SRC, policy_test)
    if include_bazel_lock:
        bazel_lock.write_text('{"lockFileVersion": 11, "status": "initial"}\n', encoding="utf-8")
    if include_interfaces:
        locked = cascade.read_cargo_lock_packages(cargo_lock)
        interfaces_spec.write_text(
            "# Interfaces\n\n"
            + cascade.render_interfaces_upstream_pins_block(locked)
            + "\n\n## Trailing Prose\n",
            encoding="utf-8",
        )
    return cargo_toml, cargo_lock, policy_test, bazel_lock, interfaces_spec


def _make_mock_cargo(
    tmp_dir: Path,
    checksum_map: Dict[str, str],
    *,
    dactyl_by_memoria: Optional[Dict[str, str]] = None,
    fail: bool = False,
) -> Path:
    """Create a deterministic mock `cargo` binary that updates Cargo.lock from Cargo.toml."""
    mock_path = tmp_dir / "mock-cargo"
    if fail:
        script = f"#!{sys.executable}\nimport sys\nsys.stderr.write('simulated cargo failure\\n')\nsys.exit(101)\n"
    else:
        checksums_json = json.dumps(checksum_map)
        dactyl_map_json = json.dumps(dactyl_by_memoria or {})
        script = (
            f"#!{sys.executable}\n"
            "import json, re, sys\n"
            "from pathlib import Path\n\n"
            'assert sys.argv[1:] == ["update", "-p", "memoria-core"], '
            'f"unexpected args: {sys.argv[1:]}"\n'
            f"checksums = json.loads({checksums_json!r})\n"
            f"dactyl_by_memoria = json.loads({dactyl_map_json!r})\n"
            'toml_text = Path("Cargo.toml").read_text(encoding="utf-8")\n'
            'assert not re.search(r"(?m)^dactyl-db\\s*=", toml_text), "dactyl-db must not be direct in Cargo.toml"\n'
            'lock_path = Path("Cargo.lock")\n'
            'lock_text = lock_path.read_text(encoding="utf-8")\n\n'
            'm = re.search(r\'(?m)^memoria-core\\s*=\\s*(?:"=([^"]+)"|\\{[^\\n}]*version\\s*=\\s*"=([^"]+)")\', toml_text)\n'
            'assert m, "missing memoria-core in Cargo.toml"\n'
            'memoria_ver = (m.group(1) or m.group(2)).strip()\n'
            'dactyl_ver = dactyl_by_memoria[memoria_ver]\n'
            'for dep, ver in (("memoria-core", memoria_ver), ("dactyl-db", dactyl_ver)):\n'
            '    chk = checksums[f"{dep}@{ver}"]\n'
            "    pat = (\n"
            '        r\'((?:^|\\n)\\[\\[package\\]\\]\\nname = "\'\n'
            "        + re.escape(dep)\n"
            '        + r\'"\\nversion = ")[^"]+("\\nsource = "[^"]+"\\nchecksum = ")[0-9a-f]{64}(")\'\n'
            "    )\n"
            "    lock_text, n = re.subn(\n"
            "        pat,\n"
            '        lambda m, v=ver, c=chk: f"{m.group(1)}{v}{m.group(2)}{c}{m.group(3)}",\n'
            "        lock_text,\n"
            "    )\n"
            '    assert n == 1, f"failed to patch {dep} in Cargo.lock (n={n})"\n\n'
            'lock_path.write_text(lock_text, encoding="utf-8")\n'
        )
    mock_path.write_text(script, encoding="utf-8")
    os.chmod(mock_path, os.stat(mock_path).st_mode | stat.S_IXUSR)
    return mock_path


def _make_mock_bazel(tmp_dir: Path, *, fail: bool = False) -> Path:
    """Create a deterministic mock `bazelisk` binary verifying exact mod deps args."""
    mock_path = tmp_dir / "mock-bazelisk"
    if fail:
        script = (
            f"#!{sys.executable}\n"
            "from pathlib import Path\n"
            "import sys\n"
            'Path("MODULE.bazel.lock").write_text(\'{"corrupted": true}\\n\', encoding="utf-8")\n'
            'sys.stderr.write("simulated bazelisk failure\\n")\n'
            "sys.exit(2)\n"
        )
    else:
        script = (
            f"#!{sys.executable}\n"
            "from pathlib import Path\n"
            "import sys\n"
            'assert sys.argv[1:] == ["mod", "deps", "--lockfile_mode=update"], f"unexpected args: {sys.argv[1:]}"\n'
            'Path("MODULE.bazel.lock").write_text(\'{"lockFileVersion": 11, "status": "updated"}\\n\', encoding="utf-8")\n'
        )
    mock_path.write_text(script, encoding="utf-8")
    os.chmod(mock_path, os.stat(mock_path).st_mode | stat.S_IXUSR)
    return mock_path


def _run_cli(args: List[str]) -> Tuple[int, Dict[str, Any], str]:
    proc = subprocess.run(
        [sys.executable, str(SCRIPT_PATH)] + args,
        capture_output=True,
        text=True,
        check=False,
    )
    payload = json.loads(proc.stdout) if proc.stdout.strip().startswith("{") else {}
    return proc.returncode, payload, proc.stderr


class TestDecapodCascadeUpgradeDeps(unittest.TestCase):
    def test_converged_idempotent_noop_makes_zero_edits_even_when_newer_dactyl_exists(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            cargo_toml, cargo_lock, policy_test, _, interfaces_spec = _copy_workspace_files(tmp_dir)
            current_toml = cascade.read_cargo_toml_pins(cargo_toml)
            current_lock = cascade.read_cargo_lock_packages(cargo_lock)
            before_toml = cargo_toml.read_bytes()
            before_lock = cargo_lock.read_bytes()
            before_policy = policy_test.read_bytes()
            before_interfaces = interfaces_spec.read_bytes()

            # Even if a newer dactyl-db 0.99.0 is released on crates.io & GitHub,
            # memoria-core still declares =current_lock["dactyl-db"]["version"], so decapod MUST NOT
            # advance dactyl-db independently ahead of memoria-core!
            fixture_path = tmp_dir / "converged.json"
            fixture_path.write_text(
                json.dumps(
                    _make_fixture(
                        memoria_ver=current_toml["memoria-core"],
                        dactyl_ver=current_lock["dactyl-db"]["version"],
                        dactyl_latest_ver="0.99.0",
                    )
                ),
                encoding="utf-8",
            )

            rc, payload, stderr = _run_cli(
                [
                    "--apply",
                    "--json",
                    "--fixtures-json",
                    str(fixture_path),
                    "--cargo-toml",
                    str(cargo_toml),
                    "--cargo-lock",
                    str(cargo_lock),
                    "--policy-test",
                    str(policy_test),
                    "--interfaces-spec",
                    str(interfaces_spec),
                ]
            )
            self.assertEqual(rc, 0, msg=stderr)
            self.assertEqual(payload["status"], "converged")
            self.assertEqual(payload["upstream_driver"], "memoria-core")
            self.assertFalse(payload["applied"])
            self.assertEqual(payload["changes"], {})
            self.assertEqual(cargo_toml.read_bytes(), before_toml)
            self.assertEqual(cargo_lock.read_bytes(), before_lock)
            self.assertEqual(policy_test.read_bytes(), before_policy)
            self.assertEqual(interfaces_spec.read_bytes(), before_interfaces)

    def test_memoria_driven_lockstep_upgrade_syncs_manifest_lock_policy_bazel_and_interfaces(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            cargo_toml, cargo_lock, policy_test, bazel_lock, interfaces_spec = (
                _copy_workspace_files(tmp_dir, include_bazel_lock=True, include_interfaces=True)
            )
            before_toml = cargo_toml.read_bytes()
            before_lock = cargo_lock.read_bytes()
            before_policy = policy_test.read_bytes()
            before_bazel = bazel_lock.read_bytes()
            before_interfaces = interfaces_spec.read_bytes()

            # Simulate real diamond scenario: dactyl-db 0.31.1 is latest on crates.io,
            # while memoria-core 0.6.0 pins exact transitive dactyl-db = "=0.31.0".
            memoria_new = "0.6.0"
            dactyl_declared = "0.31.0"
            dactyl_latest = "0.31.1"
            dactyl_chk = "a" * 64
            memoria_chk = "b" * 64

            fixture_path = tmp_dir / "upgrade.json"
            fixture_path.write_text(
                json.dumps(
                    _make_fixture(
                        memoria_ver=memoria_new,
                        dactyl_ver=dactyl_declared,
                        dactyl_latest_ver=dactyl_latest,
                    )
                ),
                encoding="utf-8",
            )
            mock_cargo = _make_mock_cargo(
                tmp_dir,
                {
                    f"dactyl-db@{dactyl_declared}": dactyl_chk,
                    f"memoria-core@{memoria_new}": memoria_chk,
                },
                dactyl_by_memoria={memoria_new: dactyl_declared},
            )
            mock_bazel = _make_mock_bazel(tmp_dir)

            # 1. Dry-run makes zero edits and resolves dactyl-db strictly to 0.30.0 (not 0.30.1).
            rc_dry, pay_dry, stderr_dry = _run_cli(
                [
                    "--dry-run",
                    "--json",
                    "--fixtures-json",
                    str(fixture_path),
                    "--cargo-toml",
                    str(cargo_toml),
                    "--cargo-lock",
                    str(cargo_lock),
                    "--policy-test",
                    str(policy_test),
                    "--interfaces-spec",
                    str(interfaces_spec),
                    "--cargo-bin",
                    str(mock_cargo),
                    "--update-bazel-lock",
                    "--bazel-bin",
                    str(mock_bazel),
                ]
            )
            self.assertEqual(rc_dry, 0, msg=stderr_dry)
            self.assertEqual(pay_dry["status"], "dry_run_update")
            self.assertFalse(pay_dry["applied"])
            self.assertEqual(
                pay_dry["next_pins"],
                {"dactyl-db": dactyl_declared, "memoria-core": memoria_new},
            )
            self.assertEqual(cargo_toml.read_bytes(), before_toml)
            self.assertEqual(cargo_lock.read_bytes(), before_lock)
            self.assertEqual(policy_test.read_bytes(), before_policy)
            self.assertEqual(bazel_lock.read_bytes(), before_bazel)
            self.assertEqual(interfaces_spec.read_bytes(), before_interfaces)

            # 2. Apply updates Cargo.toml, Cargo.lock, policy test, MODULE.bazel.lock, and INTERFACES.md.
            summary_path = tmp_dir / "summary.md"
            rc_apply, pay_apply, stderr_apply = _run_cli(
                [
                    "--apply",
                    "--json",
                    "--fixtures-json",
                    str(fixture_path),
                    "--cargo-toml",
                    str(cargo_toml),
                    "--cargo-lock",
                    str(cargo_lock),
                    "--policy-test",
                    str(policy_test),
                    "--interfaces-spec",
                    str(interfaces_spec),
                    "--cargo-bin",
                    str(mock_cargo),
                    "--update-bazel-lock",
                    "--bazel-bin",
                    str(mock_bazel),
                    "--summary-file",
                    str(summary_path),
                ]
            )
            self.assertEqual(rc_apply, 0, msg=stderr_apply)
            self.assertEqual(pay_apply["status"], "updated")
            self.assertTrue(pay_apply["applied"])
            self.assertTrue(pay_apply["bazel_lock_updated"])
            self.assertTrue(pay_apply["interfaces_spec_updated"])
            self.assertEqual(
                pay_apply["next_pins"],
                {"dactyl-db": dactyl_declared, "memoria-core": memoria_new},
            )
            self.assertEqual(
                pay_apply["next_checksums"],
                {"dactyl-db": dactyl_chk, "memoria-core": memoria_chk},
            )

            toml_text = cargo_toml.read_text(encoding="utf-8")
            self.assertIsNone(re.search(r"(?m)^dactyl-db\s*=", toml_text))
            self.assertIn(
                f'memoria-core = {{ version = "={memoria_new}", features = ["cloud-dactyl", "data-handler-sqlite", "data-handler-neon"] }}',
                toml_text,
            )

            policy_pins = cascade.read_policy_test_pins(policy_test)
            self.assertEqual(
                policy_pins,
                {
                    "dactyl-db": {"version": dactyl_declared, "checksum": dactyl_chk},
                    "memoria-core": {"version": memoria_new, "checksum": memoria_chk},
                },
            )
            self.assertIn('"updated"', bazel_lock.read_text(encoding="utf-8"))
            interfaces_text = interfaces_spec.read_text(encoding="utf-8")
            self.assertIn(
                f"| `memoria-core` | `DecapodLabs/memoria` | `={memoria_new}` (direct `Cargo.toml`) | `{memoria_chk}` |",
                interfaces_text,
            )
            self.assertIn(
                f"| `dactyl-db` | `DecapodLabs/dactyl` | `={dactyl_declared}` (transitive via `memoria-core`) | `{dactyl_chk}` |",
                interfaces_text,
            )
            self.assertIn("## Trailing Prose", interfaces_text)
            self.assertIn(dactyl_chk, summary_path.read_text(encoding="utf-8"))

            # 3. Second --apply converges cleanly with zero additional edits.
            snap_toml = cargo_toml.read_bytes()
            snap_lock = cargo_lock.read_bytes()
            snap_policy = policy_test.read_bytes()
            snap_bazel = bazel_lock.read_bytes()
            snap_interfaces = interfaces_spec.read_bytes()
            rc2, pay2, stderr2 = _run_cli(
                [
                    "--apply",
                    "--json",
                    "--fixtures-json",
                    str(fixture_path),
                    "--cargo-toml",
                    str(cargo_toml),
                    "--cargo-lock",
                    str(cargo_lock),
                    "--policy-test",
                    str(policy_test),
                    "--interfaces-spec",
                    str(interfaces_spec),
                    "--cargo-bin",
                    str(mock_cargo),
                    "--update-bazel-lock",
                    "--bazel-bin",
                    str(mock_bazel),
                ]
            )
            self.assertEqual(rc2, 0, msg=stderr2)
            self.assertEqual(pay2["status"], "converged")
            self.assertFalse(pay2["applied"])
            self.assertEqual(cargo_toml.read_bytes(), snap_toml)
            self.assertEqual(cargo_lock.read_bytes(), snap_lock)
            self.assertEqual(policy_test.read_bytes(), snap_policy)
            self.assertEqual(bazel_lock.read_bytes(), snap_bazel)
            self.assertEqual(interfaces_spec.read_bytes(), snap_interfaces)

    def test_downgrade_refusal_exits_4_with_zero_edits(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            cargo_toml, cargo_lock, policy_test, _, interfaces_spec = _copy_workspace_files(tmp_dir)
            before_toml = cargo_toml.read_bytes()
            before_lock = cargo_lock.read_bytes()
            before_policy = policy_test.read_bytes()
            before_interfaces = interfaces_spec.read_bytes()

            # Case A: memoria-core advances to 0.6.0 but declares downgraded dactyl-db 0.29.0 < 0.30.0.
            f1 = tmp_dir / "downgrade_dactyl.json"
            f1.write_text(
                json.dumps(_make_fixture(memoria_ver="0.6.0", dactyl_ver="0.29.0")),
                encoding="utf-8",
            )
            rc1, pay1, _ = _run_cli(
                [
                    "--apply",
                    "--json",
                    "--fixtures-json",
                    str(f1),
                    "--cargo-toml",
                    str(cargo_toml),
                    "--cargo-lock",
                    str(cargo_lock),
                    "--policy-test",
                    str(policy_test),
                    "--interfaces-spec",
                    str(interfaces_spec),
                ]
            )
            self.assertEqual(rc1, 4)
            self.assertEqual(pay1["status"], "downgrade_refused")
            self.assertFalse(pay1["applied"])

            # Case B: memoria-core downgrade (0.4.9 < 0.5.0).
            f2 = tmp_dir / "downgrade_memoria.json"
            f2.write_text(
                json.dumps(_make_fixture(memoria_ver="0.4.9", dactyl_ver="0.30.0")),
                encoding="utf-8",
            )
            rc2, pay2, _ = _run_cli(
                [
                    "--apply",
                    "--json",
                    "--fixtures-json",
                    str(f2),
                    "--cargo-toml",
                    str(cargo_toml),
                    "--cargo-lock",
                    str(cargo_lock),
                    "--policy-test",
                    str(policy_test),
                    "--interfaces-spec",
                    str(interfaces_spec),
                ]
            )
            self.assertEqual(rc2, 4)
            self.assertEqual(pay2["status"], "downgrade_refused")
            self.assertFalse(pay2["applied"])
            self.assertEqual(cargo_toml.read_bytes(), before_toml)
            self.assertEqual(cargo_lock.read_bytes(), before_lock)
            self.assertEqual(policy_test.read_bytes(), before_policy)
            self.assertEqual(interfaces_spec.read_bytes(), before_interfaces)

    def test_diamond_skew_missing_dactyl_dep_or_parity_exits_3_with_zero_edits(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            cargo_toml, cargo_lock, policy_test, _, interfaces_spec = _copy_workspace_files(tmp_dir)
            before_toml = cargo_toml.read_bytes()
            before_lock = cargo_lock.read_bytes()
            before_policy = policy_test.read_bytes()
            before_interfaces = interfaces_spec.read_bytes()

            cases = [
                (
                    "memoria_missing_dactyl_dep",
                    _make_fixture(memoria_ver="0.5.0", dactyl_ver="0.30.0", omit_dactyl_dep=True),
                ),
                (
                    "memoria_non_exact_dactyl_req_caret",
                    _make_fixture(memoria_ver="0.5.0", dactyl_ver="0.30.0", dactyl_dep_req="^0.30.0"),
                ),
                (
                    "memoria_non_exact_dactyl_req_bare",
                    _make_fixture(memoria_ver="0.5.0", dactyl_ver="0.30.0", dactyl_dep_req="0.30.0"),
                ),
                (
                    "declared_dactyl_missing_on_crates_io",
                    _make_fixture(
                        memoria_ver="0.5.0",
                        dactyl_ver="0.30.0",
                        dactyl_latest_ver="0.30.1",
                        dactyl_crates_published=False,
                    ),
                ),
                (
                    "declared_dactyl_yanked_on_crates_io",
                    _make_fixture(
                        memoria_ver="0.5.0",
                        dactyl_ver="0.30.0",
                        dactyl_yanked=True,
                    ),
                ),
                (
                    "declared_dactyl_missing_github_release",
                    _make_fixture(
                        memoria_ver="0.5.0",
                        dactyl_ver="0.30.0",
                        dactyl_latest_ver="0.30.1",
                        omit_dactyl_release=True,
                    ),
                ),
                (
                    "declared_dactyl_draft_github_release",
                    _make_fixture(
                        memoria_ver="0.5.0",
                        dactyl_ver="0.30.0",
                        dactyl_release_draft=True,
                    ),
                ),
                (
                    "memoria_ai_parity_lag",
                    _make_fixture(memoria_ver="0.5.0", dactyl_ver="0.30.0", memoria_ai_ver="0.4.0"),
                ),
                (
                    "missing_memoria_release",
                    _make_fixture(memoria_ver="0.5.0", dactyl_ver="0.30.0", omit_memoria_release=True),
                ),
            ]
            for name, fixture in cases:
                fpath = tmp_dir / f"{name}.json"
                fpath.write_text(json.dumps(fixture), encoding="utf-8")
                rc, payload, _ = _run_cli(
                    [
                        "--apply",
                        "--json",
                        "--fixtures-json",
                        str(fpath),
                        "--cargo-toml",
                        str(cargo_toml),
                        "--cargo-lock",
                        str(cargo_lock),
                        "--policy-test",
                        str(policy_test),
                        "--interfaces-spec",
                        str(interfaces_spec),
                    ]
                )
                self.assertEqual(rc, 3, msg=f"case {name} expected exit 3, got {rc}: {payload}")
                self.assertEqual(payload["status"], "waiting_on_upstream", msg=f"case {name}")
                self.assertFalse(payload["applied"], msg=f"case {name}")
                self.assertEqual(cargo_toml.read_bytes(), before_toml)
                self.assertEqual(cargo_lock.read_bytes(), before_lock)
                self.assertEqual(policy_test.read_bytes(), before_policy)
                self.assertEqual(interfaces_spec.read_bytes(), before_interfaces)

    def test_rollback_restores_all_files_on_cargo_or_bazel_failure(self) -> None:
        for fail_stage in ("cargo", "bazel"):
            with tempfile.TemporaryDirectory() as tmp:
                tmp_dir = Path(tmp)
                cargo_toml, cargo_lock, policy_test, bazel_lock, interfaces_spec = (
                    _copy_workspace_files(tmp_dir, include_bazel_lock=True, include_interfaces=True)
                )
                before_toml = cargo_toml.read_bytes()
                before_lock = cargo_lock.read_bytes()
                before_policy = policy_test.read_bytes()
                before_bazel = bazel_lock.read_bytes()
                before_interfaces = interfaces_spec.read_bytes()

                fixture_path = tmp_dir / "upgrade.json"
                fixture_path.write_text(
                    json.dumps(_make_fixture(memoria_ver="0.6.0", dactyl_ver="0.31.0")),
                    encoding="utf-8",
                )
                mock_cargo = _make_mock_cargo(
                    tmp_dir,
                    {"dactyl-db@0.31.0": "a" * 64, "memoria-core@0.6.0": "b" * 64},
                    dactyl_by_memoria={"0.6.0": "0.31.0"},
                    fail=(fail_stage == "cargo"),
                )
                mock_bazel = _make_mock_bazel(tmp_dir, fail=(fail_stage == "bazel"))

                rc, payload, _ = _run_cli(
                    [
                        "--apply",
                        "--json",
                        "--fixtures-json",
                        str(fixture_path),
                        "--cargo-toml",
                        str(cargo_toml),
                        "--cargo-lock",
                        str(cargo_lock),
                        "--policy-test",
                        str(policy_test),
                        "--interfaces-spec",
                        str(interfaces_spec),
                        "--cargo-bin",
                        str(mock_cargo),
                        "--update-bazel-lock",
                        "--bazel-bin",
                        str(mock_bazel),
                    ]
                )
                self.assertEqual(rc, 1, msg=f"fail_stage={fail_stage}")
                self.assertEqual(payload["status"], "error", msg=f"fail_stage={fail_stage}")
                self.assertEqual(cargo_toml.read_bytes(), before_toml, msg=f"fail_stage={fail_stage}")
                self.assertEqual(cargo_lock.read_bytes(), before_lock, msg=f"fail_stage={fail_stage}")
                self.assertEqual(policy_test.read_bytes(), before_policy, msg=f"fail_stage={fail_stage}")
                self.assertEqual(bazel_lock.read_bytes(), before_bazel, msg=f"fail_stage={fail_stage}")
                self.assertEqual(interfaces_spec.read_bytes(), before_interfaces, msg=f"fail_stage={fail_stage}")


class TestDecapodCascadeWorkflowInvariants(unittest.TestCase):
    def test_live_v2_cascade_workflows_match_reviewed_digests_and_fixtures(self) -> None:
        # In Step-2 v2 activation (on top of v0.204.1), both live workflows under
        # .github/workflows/ must exist and match tests/fixtures/ byte-for-byte at the exact
        # SHA-256 digests admitted in src/decapod/core/readiness_profile.rs.
        pairs = [
            (EMIT_CASCADE_WORKFLOW, EMIT_CASCADE_FIXTURE, EXPECTED_EMIT_DIGEST),
            (CASCADE_UPGRADE_WORKFLOW, CASCADE_UPGRADE_FIXTURE, EXPECTED_UPGRADE_DIGEST),
        ]
        for live, fixture, expected_digest in pairs:
            self.assertTrue(live.is_file(), f"Missing live workflow {live}")
            self.assertTrue(fixture.is_file(), f"Missing reviewed fixture {fixture}")
            live_bytes = live.read_bytes()
            self.assertEqual(
                live_bytes,
                fixture.read_bytes(),
                msg=f"Active workflow {live.name} diverged from reviewed fixture {fixture.name}",
            )
            observed = "sha256:" + hashlib.sha256(live_bytes).hexdigest()
            self.assertEqual(
                observed,
                expected_digest,
                msg=f"Active workflow {live.name} digest mismatch: {observed} != {expected_digest}",
            )

    def test_live_v2_cascade_workflows_parse_as_valid_yaml_bash_and_python(self) -> None:
        ruby = shutil.which("ruby")
        self.assertIsNotNone(ruby, "ruby is required for YAML syntax verification")
        for path in (EMIT_CASCADE_WORKFLOW, CASCADE_UPGRADE_WORKFLOW):
            self.assertTrue(path.is_file(), f"Missing live workflow {path}")
            proc = subprocess.run(
                [
                    ruby,
                    "-ryaml",
                    "-e",
                    (
                        'doc = YAML.load_file(ARGV[0]); '
                        'doc["jobs"].each_value { |j| (j["steps"] || []).each { |s| '
                        'next unless s["run"]; '
                        'IO.popen(["bash", "-n"], "w") { |io| io.write(s["run"]) }; '
                        'raise "bash -n failed in #{s["name"]}" unless $?.success? } }'
                    ),
                    str(path),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, msg=f"YAML/bash error in {path.name}: {proc.stderr}")

            text = path.read_text(encoding="utf-8")
            for match in re.finditer(r"<<'PY'\n(.*?)\n\s*PY\b", text, re.S):
                lines = match.group(1).splitlines()
                indents = [len(line) - len(line.lstrip()) for line in lines if line.strip()]
                dedent = min(indents) if indents else 0
                src = "\n".join(line[dedent:] if len(line) >= dedent else line for line in lines)
                ast.parse(src)

    def test_emit_release_cascade_v2_per_target_contract_and_injection_safety(self) -> None:
        text = EMIT_CASCADE_WORKFLOW.read_text(encoding="utf-8")
        for needle in [
            "release:",
            "types: [published]",
            "workflow_dispatch:",
            "github.repository == 'DecapodLabs/decapod'",
            "CASCADE_APP_ID",
            "CASCADE_APP_PRIVATE_KEY",
            "GH_APP_ID",
            "GH_APP_PRIVATE_KEY",
            "repositories: pincher",
            "repositories: darkmatter",
            "repositories: homebrew-tap",
            "TOKEN_PINCHER:",
            "TOKEN_DARKMATTER:",
            "TOKEN_HOMEBREW_TAP:",
            "DecapodLabs/pincher",
            "DecapodLabs/darkmatter",
            "DecapodLabs/homebrew-tap",
            "upstream-release-published",
            "decapodlabs.release_cascade.v1",
            "skipped_unconfigured",
            "continue-on-error: true",
        ]:
            self.assertIn(needle, text, msg=f"emit-release-cascade.yml missing {needle!r}")
        self.assertNotIn("repositories: pincher,darkmatter,homebrew-tap", text)
        self.assertNotIn("pull_request:", text)

        for line in text.splitlines():
            stripped = line.strip()
            if "${{ inputs." in stripped or "${{ github.event." in stripped:
                self.assertRegex(
                    stripped,
                    r"^[A-Z0-9_]+:\s*\$\{\{",
                    msg=f"Unsafe inline expression outside env mapping in emit-release-cascade.yml: {line!r}",
                )

    def test_cascade_upgrade_v2_contract_and_injection_safety(self) -> None:
        text = CASCADE_UPGRADE_WORKFLOW.read_text(encoding="utf-8")
        for needle in [
            "repository_dispatch:",
            "types: [upstream-release-published]",
            "cron: '23 */2 * * *'",
            "workflow_dispatch:",
            "dry_run:",
            "github.repository == 'DecapodLabs/decapod'",
            "bazelisk/releases/download/v1.26.0/bazelisk-linux-amd64",
            "assets/tools/cascade-upgrade-deps.py",
            "--update-bazel-lock",
            "python3 -m unittest discover -s assets/tools -p 'test_*.py' -v",
            "cargo test --locked --test release_dependency_policy",
            "cargo check --locked --all-features --tests",
            "sha256sum --check",
            "decapod rpc --op specs.refresh",
            "reviewed_sources_digest",
            "decapod govern artifacts claim",
            "decapod govern plan init",
            "decapod govern plan review-spec",
            "decapod govern artifacts checkpoint",
            "createCommitOnBranch",
            "fix(deps): cascade upgrade (${CHANGES_SUMMARY})",
            "cascade/deps-upgrade",
            "CASCADE_APP_ID",
            "CASCADE_APP_PRIVATE_KEY",
            "GH_APP_ID",
            "GH_APP_PRIVATE_KEY",
            "github.token",
        ]:
            self.assertIn(needle, text, msg=f"cascade-upgrade.yml missing {needle!r}")
        self.assertNotIn("chore(deps): cascade upgrade", text)
        self.assertNotIn("pull_request:", text)

        for line in text.splitlines():
            stripped = line.strip()
            if "${{ inputs." in stripped or "${{ github.event." in stripped:
                self.assertRegex(
                    stripped,
                    r"^[A-Z0-9_]+:\s*\$\{\{",
                    msg=f"Unsafe inline expression outside env mapping in cascade-upgrade.yml: {line!r}",
                )

    def test_interfaces_spec_carries_valid_upstream_pins_block_matching_repo_lockfile(self) -> None:
        locked = cascade.read_cargo_lock_packages(CARGO_LOCK_SRC)
        self.assertTrue(cascade.has_interfaces_upstream_pins_markers(INTERFACES_SPEC_SRC))
        self.assertTrue(cascade.interfaces_upstream_pins_matches(INTERFACES_SPEC_SRC, locked))

    def test_public_repo_hygiene_zero_private_references(self) -> None:
        files_to_scan = [
            SCRIPT_PATH,
            Path(__file__).resolve(),
            CASCADE_UPGRADE_WORKFLOW,
            EMIT_CASCADE_WORKFLOW,
            CASCADE_UPGRADE_FIXTURE,
            EMIT_CASCADE_FIXTURE,
        ]
        forbidden = [
            re.compile(r"/Users/[A-Za-z0-9._-]+/"),
            re.compile(r"ghp_[A-Za-z0-9]{20,}"),
            re.compile(r"-----BEGIN (?:RSA |EC )?PRIVATE KEY-----"),
        ]
        for path in files_to_scan:
            content = path.read_text(encoding="utf-8")
            for pat in forbidden:
                self.assertIsNone(
                    pat.search(content),
                    msg=f"Forbidden pattern {pat.pattern!r} matched in {path.name}",
                )


if __name__ == "__main__":
    unittest.main()
