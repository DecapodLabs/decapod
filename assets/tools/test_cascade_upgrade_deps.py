#!/usr/bin/env python3
"""Unit tests for assets/tools/cascade-upgrade-deps.py and cascade workflows.

Run via:
  python3 -m unittest discover -s assets/tools -p 'test_*.py' -v
"""
from __future__ import annotations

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


CASCADE_UPGRADE_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "cascade-upgrade.yml"
EMIT_CASCADE_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "emit-release-cascade.yml"
CASCADE_UPGRADE_FIXTURE = REPO_ROOT / "tests" / "fixtures" / "cascade-upgrade.yml"
EMIT_CASCADE_FIXTURE = REPO_ROOT / "tests" / "fixtures" / "emit-release-cascade.yml"
EXPECTED_EMIT_DIGEST = "sha256:5a1eaa36d6dc48cabbfe340242af67fda9ba6613bedc81bb2dda07afce5b84ea"
EXPECTED_UPGRADE_DIGEST = "sha256:5683f09bd24e2d29f7940e0614be3041b72f74cc23d8ff7d2b1ddd21796805d3"


def _load_module():
    spec = importlib.util.spec_from_file_location("decapod_cascade_upgrade_deps", SCRIPT_PATH)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


cascade = _load_module()


def _make_fixture(
    *,
    dactyl_ver: str = "0.29.0",
    memoria_ver: str = "0.2.0",
    memoria_ai_ver: Optional[str] = None,
    dactyl_crates_ver: Optional[str] = None,
    memoria_core_crates_ver: Optional[str] = None,
    omit_dactyl_release: bool = False,
    omit_memoria_release: bool = False,
) -> Dict[str, Any]:
    dactyl_releases: List[Dict[str, Any]] = [
        {
            "tag_name": f"v{dactyl_ver}-rc.1",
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
                "draft": False,
                "prerelease": False,
                "published_at": "2026-12-25T01:00:00Z",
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
                "published_at": "2026-12-25T01:00:00Z",
            }
        )

    return {
        "releases": {
            "DecapodLabs/dactyl": dactyl_releases,
            "DecapodLabs/memoria": memoria_releases,
        },
        "crates": {
            "dactyl-db": dactyl_ver if dactyl_crates_ver is None else dactyl_crates_ver,
            "memoria-core": (
                memoria_ver if memoria_core_crates_ver is None else memoria_core_crates_ver
            ),
            "memoria-ai": memoria_ver if memoria_ai_ver is None else memoria_ai_ver,
        },
    }


def _copy_workspace_files(tmp_dir: Path) -> Tuple[Path, Path, Path]:
    cargo_toml = tmp_dir / "Cargo.toml"
    cargo_lock = tmp_dir / "Cargo.lock"
    tests_dir = tmp_dir / "tests"
    tests_dir.mkdir(parents=True, exist_ok=True)
    policy_test = tests_dir / "release_dependency_policy.rs"
    shutil.copy2(CARGO_TOML_SRC, cargo_toml)
    shutil.copy2(CARGO_LOCK_SRC, cargo_lock)
    shutil.copy2(POLICY_TEST_SRC, policy_test)
    return cargo_toml, cargo_lock, policy_test


def _make_mock_cargo(tmp_dir: Path, checksum_map: Dict[str, str]) -> Path:
    """Create a deterministic mock `cargo` binary that updates Cargo.lock from Cargo.toml."""
    mock_path = tmp_dir / "mock-cargo"
    checksums_json = json.dumps(checksum_map)
    script = (
        f"#!{sys.executable}\n"
        "import json, re, sys\n"
        "from pathlib import Path\n\n"
        'assert sys.argv[1:] == ["update", "-p", "dactyl-db", "-p", "memoria-core"], '
        'f"unexpected args: {sys.argv[1:]}"\n'
        f"checksums = json.loads({checksums_json!r})\n"
        'toml_text = Path("Cargo.toml").read_text(encoding="utf-8")\n'
        'lock_path = Path("Cargo.lock")\n'
        'lock_text = lock_path.read_text(encoding="utf-8")\n\n'
        "def extract_ver(dep):\n"
        '    pat = r"(?m)^" + re.escape(dep) + r\'\\s*=\\s*(?:"=([^"]+)"|\\{[^\\n}]*version\\s*=\\s*"=([^"]+)")\'\n'
        "    m = re.search(pat, toml_text)\n"
        '    assert m, f"missing {dep} in Cargo.toml"\n'
        "    return (m.group(1) or m.group(2)).strip()\n\n"
        'for dep in ("dactyl-db", "memoria-core"):\n'
        "    ver = extract_ver(dep)\n"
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
    def test_converged_idempotent_noop_makes_zero_edits(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            cargo_toml, cargo_lock, policy_test = _copy_workspace_files(tmp_dir)
            current = cascade.read_cargo_toml_pins(cargo_toml)
            before_toml = cargo_toml.read_bytes()
            before_lock = cargo_lock.read_bytes()
            before_policy = policy_test.read_bytes()

            fixture_path = tmp_dir / "converged.json"
            fixture_path.write_text(
                json.dumps(
                    _make_fixture(
                        dactyl_ver=current["dactyl-db"],
                        memoria_ver=current["memoria-core"],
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
                ]
            )
            self.assertEqual(rc, 0, msg=stderr)
            self.assertEqual(payload["status"], "converged")
            self.assertFalse(payload["applied"])
            self.assertEqual(payload["changes"], {})
            self.assertEqual(cargo_toml.read_bytes(), before_toml)
            self.assertEqual(cargo_lock.read_bytes(), before_lock)
            self.assertEqual(policy_test.read_bytes(), before_policy)

    def test_clean_upgrade_both_crates_syncs_manifest_lockfile_and_policy_test(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            cargo_toml, cargo_lock, policy_test = _copy_workspace_files(tmp_dir)
            before_toml = cargo_toml.read_bytes()
            before_lock = cargo_lock.read_bytes()
            before_policy = policy_test.read_bytes()

            dactyl_new = "0.30.0"
            memoria_new = "0.3.0"
            dactyl_chk = "a" * 64
            memoria_chk = "b" * 64

            fixture_path = tmp_dir / "upgrade.json"
            fixture_path.write_text(
                json.dumps(_make_fixture(dactyl_ver=dactyl_new, memoria_ver=memoria_new)),
                encoding="utf-8",
            )
            mock_cargo = _make_mock_cargo(
                tmp_dir,
                {
                    f"dactyl-db@{dactyl_new}": dactyl_chk,
                    f"memoria-core@{memoria_new}": memoria_chk,
                },
            )

            # 1. Dry-run makes zero edits and reports dry_run_update.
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
                    "--cargo-bin",
                    str(mock_cargo),
                ]
            )
            self.assertEqual(rc_dry, 0, msg=stderr_dry)
            self.assertEqual(pay_dry["status"], "dry_run_update")
            self.assertFalse(pay_dry["applied"])
            self.assertEqual(set(pay_dry["changes"].keys()), {"dactyl-db", "memoria-core"})
            self.assertEqual(cargo_toml.read_bytes(), before_toml)
            self.assertEqual(cargo_lock.read_bytes(), before_lock)
            self.assertEqual(policy_test.read_bytes(), before_policy)

            # 2. Apply updates Cargo.toml (preserving dactyl features), Cargo.lock, and policy test.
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
                    "--cargo-bin",
                    str(mock_cargo),
                    "--summary-file",
                    str(summary_path),
                ]
            )
            self.assertEqual(rc_apply, 0, msg=stderr_apply)
            self.assertEqual(pay_apply["status"], "updated")
            self.assertTrue(pay_apply["applied"])
            self.assertEqual(pay_apply["next_pins"], {"dactyl-db": dactyl_new, "memoria-core": memoria_new})
            self.assertEqual(pay_apply["next_checksums"], {"dactyl-db": dactyl_chk, "memoria-core": memoria_chk})

            toml_text = cargo_toml.read_text(encoding="utf-8")
            self.assertIn(f'dactyl-db = {{ version = "={dactyl_new}", features = ["sqlite", "neon"] }}', toml_text)
            self.assertIn(f'memoria-core = "={memoria_new}"', toml_text)

            policy_pins = cascade.read_policy_test_pins(policy_test)
            self.assertEqual(
                policy_pins,
                {
                    "dactyl-db": {"version": dactyl_new, "checksum": dactyl_chk},
                    "memoria-core": {"version": memoria_new, "checksum": memoria_chk},
                },
            )
            self.assertIn(dactyl_chk, summary_path.read_text(encoding="utf-8"))

            # 3. Second --apply converges cleanly with zero additional edits.
            snap_toml = cargo_toml.read_bytes()
            snap_lock = cargo_lock.read_bytes()
            snap_policy = policy_test.read_bytes()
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
                    "--cargo-bin",
                    str(mock_cargo),
                ]
            )
            self.assertEqual(rc2, 0, msg=stderr2)
            self.assertEqual(pay2["status"], "converged")
            self.assertFalse(pay2["applied"])
            self.assertEqual(cargo_toml.read_bytes(), snap_toml)
            self.assertEqual(cargo_lock.read_bytes(), snap_lock)
            self.assertEqual(policy_test.read_bytes(), snap_policy)

    def test_single_crate_upgrade_preserves_unchanged_crate(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            cargo_toml, cargo_lock, policy_test = _copy_workspace_files(tmp_dir)
            orig_pins = cascade.read_cargo_toml_pins(cargo_toml)
            orig_lock = cascade.read_cargo_lock_packages(cargo_lock)

            dactyl_new = "0.30.0"
            dactyl_new_chk = "c" * 64
            fixture_path = tmp_dir / "dactyl_only.json"
            fixture_path.write_text(
                json.dumps(
                    _make_fixture(
                        dactyl_ver=dactyl_new,
                        memoria_ver=orig_pins["memoria-core"],
                    )
                ),
                encoding="utf-8",
            )
            mock_cargo = _make_mock_cargo(
                tmp_dir,
                {
                    f"dactyl-db@{dactyl_new}": dactyl_new_chk,
                    f"memoria-core@{orig_pins['memoria-core']}": orig_lock["memoria-core"]["checksum"],
                },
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
                    "--cargo-bin",
                    str(mock_cargo),
                ]
            )
            self.assertEqual(rc, 0, msg=stderr)
            self.assertEqual(payload["status"], "updated")
            self.assertEqual(list(payload["changes"].keys()), ["dactyl-db"])
            policy_pins = cascade.read_policy_test_pins(policy_test)
            self.assertEqual(policy_pins["dactyl-db"], {"version": dactyl_new, "checksum": dactyl_new_chk})
            self.assertEqual(
                policy_pins["memoria-core"],
                {
                    "version": orig_pins["memoria-core"],
                    "checksum": orig_lock["memoria-core"]["checksum"],
                },
            )

    def test_downgrade_refusal_exits_4_with_zero_edits(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            cargo_toml, cargo_lock, policy_test = _copy_workspace_files(tmp_dir)
            before_toml = cargo_toml.read_bytes()
            before_lock = cargo_lock.read_bytes()
            before_policy = policy_test.read_bytes()

            # Case A: dactyl-db downgrade (0.28.0 < 0.29.0).
            f1 = tmp_dir / "downgrade_dactyl.json"
            f1.write_text(json.dumps(_make_fixture(dactyl_ver="0.28.0", memoria_ver="0.2.0")), encoding="utf-8")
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
                ]
            )
            self.assertEqual(rc1, 4)
            self.assertEqual(pay1["status"], "downgrade_refused")
            self.assertFalse(pay1["applied"])

            # Case B: memoria-core downgrade (0.1.9 < 0.2.0).
            f2 = tmp_dir / "downgrade_memoria.json"
            f2.write_text(json.dumps(_make_fixture(dactyl_ver="0.30.0", memoria_ver="0.1.9")), encoding="utf-8")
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
                ]
            )
            self.assertEqual(rc2, 4)
            self.assertEqual(pay2["status"], "downgrade_refused")
            self.assertFalse(pay2["applied"])
            self.assertEqual(cargo_toml.read_bytes(), before_toml)
            self.assertEqual(cargo_lock.read_bytes(), before_lock)
            self.assertEqual(policy_test.read_bytes(), before_policy)

    def test_incomplete_upstream_or_crate_parity_skew_exits_3_with_zero_edits(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_dir = Path(tmp)
            cargo_toml, cargo_lock, policy_test = _copy_workspace_files(tmp_dir)
            before_toml = cargo_toml.read_bytes()
            before_lock = cargo_lock.read_bytes()
            before_policy = policy_test.read_bytes()

            cases = [
                ("missing_dactyl_release", _make_fixture(dactyl_ver="0.30.0", omit_dactyl_release=True)),
                ("dactyl_crate_lag", _make_fixture(dactyl_ver="0.30.0", dactyl_crates_ver="0.29.0")),
                ("memoria_ai_parity_lag", _make_fixture(memoria_ver="0.3.0", memoria_ai_ver="0.2.0")),
                ("missing_memoria_release", _make_fixture(memoria_ver="0.3.0", omit_memoria_release=True)),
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
                    ]
                )
                self.assertEqual(rc, 3, msg=f"case {name} expected exit 3, got {rc}: {payload}")
                self.assertEqual(payload["status"], "waiting_on_upstream", msg=f"case {name}")
                self.assertFalse(payload["applied"], msg=f"case {name}")
                self.assertEqual(cargo_toml.read_bytes(), before_toml)
                self.assertEqual(cargo_lock.read_bytes(), before_lock)
                self.assertEqual(policy_test.read_bytes(), before_policy)


class TestDecapodCascadeWorkflowInvariants(unittest.TestCase):
    def test_live_cascade_workflows_match_reviewed_digests_and_fixtures(self) -> None:
        pairs = [
            (EMIT_CASCADE_WORKFLOW, EMIT_CASCADE_FIXTURE, EXPECTED_EMIT_DIGEST),
            (CASCADE_UPGRADE_WORKFLOW, CASCADE_UPGRADE_FIXTURE, EXPECTED_UPGRADE_DIGEST),
        ]
        for live, fixture, expected_digest in pairs:
            self.assertTrue(live.is_file(), f"Missing active workflow {live}")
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

    def test_cascade_workflows_parse_as_valid_yaml(self) -> None:
        ruby = shutil.which("ruby")
        self.assertIsNotNone(ruby, "ruby is required for YAML syntax verification")
        for path in (EMIT_CASCADE_WORKFLOW, CASCADE_UPGRADE_WORKFLOW):
            self.assertTrue(path.is_file(), f"Missing workflow {path}")
            proc = subprocess.run(
                [ruby, "-ryaml", "-e", "YAML.load_file(ARGV[0])", str(path)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, msg=f"YAML error in {path.name}: {proc.stderr}")

    def test_emit_release_cascade_workflow_contract_and_injection_safety(self) -> None:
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
            "repositories: pincher,darkmatter,homebrew-tap",
            "DecapodLabs/pincher",
            "DecapodLabs/darkmatter",
            "DecapodLabs/homebrew-tap",
            "upstream-release-published",
            "decapodlabs.release_cascade.v1",
            "skipped_unconfigured",
            "continue-on-error: true",
        ]:
            self.assertIn(needle, text, msg=f"emit-release-cascade.yml missing {needle!r}")
        self.assertNotIn("pull_request:", text)

        for line in text.splitlines():
            stripped = line.strip()
            if "${{ inputs." in stripped or "${{ github.event." in stripped:
                self.assertRegex(
                    stripped,
                    r"^[A-Z0-9_]+:\s*\$\{\{",
                    msg=f"Unsafe inline expression outside env mapping in emit-release-cascade.yml: {line!r}",
                )

    def test_cascade_upgrade_workflow_contract_and_injection_safety(self) -> None:
        text = CASCADE_UPGRADE_WORKFLOW.read_text(encoding="utf-8")
        for needle in [
            "repository_dispatch:",
            "types: [upstream-release-published]",
            "cron: '23 */2 * * *'",
            "workflow_dispatch:",
            "dry_run:",
            "github.repository == 'DecapodLabs/decapod'",
            "assets/tools/cascade-upgrade-deps.py",
            "python3 -m unittest discover -s assets/tools -p 'test_*.py' -v",
            "cargo test --locked --test release_dependency_policy",
            "cargo check --locked --all-features --tests",
            "cascade/deps-upgrade",
            "CASCADE_APP_ID",
            "CASCADE_APP_PRIVATE_KEY",
            "GH_APP_ID",
            "GH_APP_PRIVATE_KEY",
            "github.token",
        ]:
            self.assertIn(needle, text, msg=f"cascade-upgrade.yml missing {needle!r}")
        self.assertNotIn("pull_request:", text)

        for line in text.splitlines():
            stripped = line.strip()
            if "${{ inputs." in stripped or "${{ github.event." in stripped:
                self.assertRegex(
                    stripped,
                    r"^[A-Z0-9_]+:\s*\$\{\{",
                    msg=f"Unsafe inline expression outside env mapping in cascade-upgrade.yml: {line!r}",
                )

    def test_public_repo_hygiene_zero_private_references(self) -> None:
        files_to_scan = [
            SCRIPT_PATH,
            Path(__file__).resolve(),
            CASCADE_UPGRADE_WORKFLOW,
            EMIT_CASCADE_WORKFLOW,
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
