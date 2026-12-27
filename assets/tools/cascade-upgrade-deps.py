#!/usr/bin/env python3
"""Downstream Dependency Cascade Receiver & Auto-Upgrader for DecapodLabs/decapod.

Enforces the canonical ``dactyl -> memoria -> decapod -> darkmatter`` release cascade:
  1. ``DecapodLabs/memoria`` (``memoria-core``) is the sole canonical upstream driver —
     ``dactyl-db`` is NEVER advanced independently ahead of ``memoria-core``.
  2. Resolves latest stable (non-draft, non-prerelease) ``memoria-core`` (``M``) by
     independently verifying ``DecapodLabs/memoria`` GitHub Releases and ``crates.io``
     parity across both ``memoria-core`` and ``memoria-ai`` (non-yanked).
  3. Resolves the exact ``dactyl-db`` version (``D``) declared by ``memoria-core == M``
     via crates.io ``/api/v1/crates/memoria-core/{M}/dependencies`` (requiring a single
     normal ``dactyl-db`` dependency with exact ``=X.Y.Z`` pin).
  4. Independently verifies ``dactyl-db == D`` exists (non-yanked) on ``crates.io`` AND
     has a published non-draft, non-prerelease GitHub Release ``v{D}`` on
     ``DecapodLabs/dactyl``.

Zero trust in external ``repository_dispatch`` payloads.
Enforces strict monotonicity (downgrade refusal -> exit 4, zero edits),
upstream completeness & diamond-safety (missing parity or non-exact ``dactyl-db`` pin ->
exit 3, zero edits), and idempotency (already-converged pins -> exit 0,
``status: "converged"``, zero edits).

With ``--apply``:
  1. Updates the exact registry pin for ``memoria-core`` in ``Cargo.toml`` (preserving
     feature lists; ``dactyl-db`` is strictly transitive via ``memoria-core`` and never
     added directly to ``Cargo.toml``).
  2. Runs ``cargo update -p memoria-core`` to refresh ``Cargo.lock`` (which transitively
     resolves the exact pinned ``dactyl-db``) and verifies exact crates.io registry
     sources + 64-hex SHA-256 checksums for both ``memoria-core`` and ``dactyl-db``.
  3. Synchronizes the exact version and checksum assertions in
     ``tests/release_dependency_policy.rs``.
  4. Optionally runs ``bazelisk mod deps --lockfile_mode=update`` (or ``bazel``) when
     ``--update-bazel-lock`` is passed to keep ``MODULE.bazel.lock`` synchronized.
  5. Updates the bounded upstream pin block in ``.decapod/managed/specs/INTERFACES.md``
     between ``<!-- decapod-upstream-pins:start -->`` and
     ``<!-- decapod-upstream-pins:end -->`` when present.

Python 3.9+ standard library only (zero third-party dependencies).
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Dict, List, Optional, Sequence, Tuple

SCHEMA_VERSION = "decapod.cascade_upgrade.v2"
USER_AGENT = "DecapodLabs-Decapod-Cascade/2.0 (+https://github.com/DecapodLabs/decapod)"

GITHUB_API_BASE = "https://api.github.com"
CRATES_API_BASE = "https://crates.io/api/v1"
CRATES_IO_REGISTRY_SOURCE = "registry+https://github.com/rust-lang/crates.io-index"

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
DEFAULT_CARGO_TOML = REPO_ROOT / "Cargo.toml"
DEFAULT_CARGO_LOCK = REPO_ROOT / "Cargo.lock"
DEFAULT_POLICY_TEST = REPO_ROOT / "tests" / "release_dependency_policy.rs"
DEFAULT_INTERFACES_SPEC = REPO_ROOT / ".decapod" / "managed" / "specs" / "INTERFACES.md"

UPSTREAM_PINS_START_MARKER = "<!-- decapod-upstream-pins:start -->"
UPSTREAM_PINS_END_MARKER = "<!-- decapod-upstream-pins:end -->"

EXIT_OK = 0
EXIT_ERROR = 1
EXIT_WAITING_ON_UPSTREAM = 3
EXIT_DOWNGRADE_REFUSED = 4

SEMVER_RE = re.compile(r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")
EXACT_REQ_RE = re.compile(r"^=(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")

MANAGED_DEPS: Tuple[str, ...] = ("dactyl-db", "memoria-core")
DIRECT_CARGO_TOML_DEPS: Tuple[str, ...] = ("memoria-core",)
CANONICAL_UPSTREAM_DRIVER = "memoria-core"

UPSTREAM_PACKAGES: Dict[str, Dict[str, Any]] = {
    "dactyl-db": {
        "repo": "DecapodLabs/dactyl",
        "crates": ["dactyl-db"],
        "direct_in_cargo_toml": False,
        "policy_test_fn": "dactyl_release_uses_registry_version_and_matching_lockfile",
    },
    "memoria-core": {
        "repo": "DecapodLabs/memoria",
        "crates": ["memoria-core", "memoria-ai"],
        "direct_in_cargo_toml": True,
        "policy_test_fn": "memoria_core_release_uses_registry_version_and_matching_lockfile",
    },
}


class CascadeError(RuntimeError):
    """Raised on malformed manifests, lockfiles, tests, fixtures, or API errors."""


def parse_semver(value: str) -> Tuple[int, int, int]:
    if not isinstance(value, str):
        raise ValueError(f"Invalid semver: {value!r}")
    match = SEMVER_RE.fullmatch(value.strip())
    if not match:
        raise ValueError(f"Invalid strict semver X.Y.Z: {value!r}")
    return (int(match.group(1)), int(match.group(2)), int(match.group(3)))


def parse_exact_req(req: Any) -> Optional[str]:
    if not isinstance(req, str):
        return None
    match = EXACT_REQ_RE.fullmatch(req.strip())
    if not match:
        return None
    return f"{match.group(1)}.{match.group(2)}.{match.group(3)}"


def is_sha256_hex(value: Any) -> bool:
    return isinstance(value, str) and bool(SHA256_RE.fullmatch(value))


def format_utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def is_stable_release(release: Dict[str, Any]) -> bool:
    if not isinstance(release, dict):
        return False
    tag = str(release.get("tag_name") or "").strip()
    return (
        not bool(release.get("draft", False))
        and not bool(release.get("prerelease", False))
        and tag.startswith("v")
        and bool(SEMVER_RE.fullmatch(tag[1:]))
    )


def select_latest_stable_release(releases: Sequence[Dict[str, Any]]) -> Optional[Dict[str, Any]]:
    stable = [rel for rel in releases if is_stable_release(rel)]
    if not stable:
        return None
    return max(stable, key=lambda rel: parse_semver(str(rel["tag_name"])[1:]))


def _atomic_write_preserving_mode(target: Path, content: str) -> None:
    st = target.stat()
    fd, tmp_name = tempfile.mkstemp(
        prefix=f".{target.name}.", suffix=".tmp", dir=str(target.parent)
    )
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(content)
        shutil.copymode(target, tmp_path)
        os.chmod(tmp_path, st.st_mode)
        os.replace(tmp_path, target)
    except Exception:
        try:
            tmp_path.unlink(missing_ok=True)
        except Exception:
            pass
        raise


def _atomic_write_bytes_preserving_mode(target: Path, content: bytes) -> None:
    st = target.stat()
    fd, tmp_name = tempfile.mkstemp(
        prefix=f".{target.name}.", suffix=".tmp", dir=str(target.parent)
    )
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(content)
        shutil.copymode(target, tmp_path)
        os.chmod(tmp_path, st.st_mode)
        os.replace(tmp_path, target)
    except Exception:
        try:
            tmp_path.unlink(missing_ok=True)
        except Exception:
            pass
        raise


# ---------------------------------------------------------------------------
# Cargo.toml, Cargo.lock, tests/release_dependency_policy.rs, and INTERFACES.md
# ---------------------------------------------------------------------------


def _find_dependencies_section(content: str) -> Tuple[int, int]:
    m_start = re.search(r"(?m)^\[dependencies\]\s*$", content)
    if not m_start:
        raise CascadeError("Could not locate [dependencies] table in Cargo.toml")
    body_start = m_start.end()
    m_next = re.search(r"(?m)^\[", content[body_start:])
    body_end = body_start + m_next.start() if m_next else len(content)
    return body_start, body_end


def read_cargo_toml_pins(cargo_toml: Path) -> Dict[str, str]:
    if not cargo_toml.is_file():
        raise CascadeError(f"Cargo.toml not found: {cargo_toml}")
    content = cargo_toml.read_text(encoding="utf-8")
    body_start, body_end = _find_dependencies_section(content)
    section = content[body_start:body_end]

    if re.search(r"(?m)^dactyl-db\s*=", section):
        raise CascadeError(
            f"Direct 'dactyl-db' dependency is forbidden in {cargo_toml}; route strictly through memoria-core"
        )

    pins: Dict[str, str] = {}
    for dep in DIRECT_CARGO_TOML_DEPS:
        escaped = re.escape(dep)
        m_str = list(re.finditer(rf'(?m)^({escaped}\s*=\s*")=([^"]+)(")\s*$', section))
        m_inline = list(
            re.finditer(
                rf'(?m)^({escaped}\s*=\s*\{{[^\n}}]*\bversion\s*=\s*")=([^"]+)("[^\n}}]*\}})\s*$',
                section,
            )
        )
        total = len(m_str) + len(m_inline)
        if total != 1:
            raise CascadeError(
                f"Expected exactly 1 exact (=X.Y.Z) [dependencies] entry for {dep!r} in {cargo_toml}, found {total}"
            )
        ver = (m_str[0] if m_str else m_inline[0]).group(2).strip()
        parse_semver(ver)
        pins[dep] = ver
    return pins


def apply_cargo_toml_pins(cargo_toml: Path, next_pins: Dict[str, str]) -> None:
    for dep in DIRECT_CARGO_TOML_DEPS:
        parse_semver(next_pins[dep])
    content = cargo_toml.read_text(encoding="utf-8")
    body_start, body_end = _find_dependencies_section(content)
    section = content[body_start:body_end]

    updated_section = section
    for dep in DIRECT_CARGO_TOML_DEPS:
        escaped = re.escape(dep)
        new_ver = next_pins[dep]

        p_str = re.compile(rf'(?m)^({escaped}\s*=\s*")=([^"]+)(")\s*$')
        p_inline = re.compile(
            rf'(?m)^({escaped}\s*=\s*\{{[^\n}}]*\bversion\s*=\s*")=([^"]+)("[^\n}}]*\}})\s*$'
        )
        if p_str.search(updated_section):
            updated_section, count = p_str.subn(
                lambda m, v=new_ver: f"{m.group(1)}={v}{m.group(3)}",
                updated_section,
            )
        elif p_inline.search(updated_section):
            updated_section, count = p_inline.subn(
                lambda m, v=new_ver: f"{m.group(1)}={v}{m.group(3)}",
                updated_section,
            )
        else:
            count = 0
        if count != 1:
            raise CascadeError(
                f"Deterministic Cargo.toml update failed for {dep!r}: matched {count} times"
            )

    updated = content[:body_start] + updated_section + content[body_end:]
    _atomic_write_preserving_mode(cargo_toml, updated)

    verified = read_cargo_toml_pins(cargo_toml)
    if verified != {dep: next_pins[dep] for dep in DIRECT_CARGO_TOML_DEPS}:
        raise CascadeError("Post-write verification of Cargo.toml failed")


def read_cargo_lock_packages(cargo_lock: Path) -> Dict[str, Dict[str, str]]:
    """Read canonical registry version, source, and SHA-256 checksum from Cargo.lock."""
    if not cargo_lock.is_file():
        raise CascadeError(f"Cargo.lock not found: {cargo_lock}")
    text = cargo_lock.read_text(encoding="utf-8")

    blocks = re.split(r"(?m)^\[\[package\]\]\s*$", text)
    found: Dict[str, List[Dict[str, str]]] = {dep: [] for dep in MANAGED_DEPS}

    for block in blocks[1:]:
        next_table = re.search(r"(?m)^\[", block)
        body = block[: next_table.start()] if next_table else block
        m_name = re.search(r'(?m)^name\s*=\s*"([^"]+)"\s*$', body)
        if not m_name:
            continue
        pkg_name = m_name.group(1).strip()
        if pkg_name not in found:
            continue
        m_ver = re.search(r'(?m)^version\s*=\s*"([^"]+)"\s*$', body)
        m_src = re.search(r'(?m)^source\s*=\s*"([^"]+)"\s*$', body)
        m_chk = re.search(r'(?m)^checksum\s*=\s*"([^"]+)"\s*$', body)
        found[pkg_name].append(
            {
                "version": m_ver.group(1).strip() if m_ver else "",
                "source": m_src.group(1).strip() if m_src else "",
                "checksum": m_chk.group(1).strip() if m_chk else "",
            }
        )

    result: Dict[str, Dict[str, str]] = {}
    for dep in MANAGED_DEPS:
        entries = found[dep]
        if len(entries) != 1:
            raise CascadeError(
                f"Expected exactly 1 [[package]] entry for {dep!r} in {cargo_lock}, found {len(entries)}"
            )
        entry = entries[0]
        parse_semver(entry["version"])
        if entry["source"] != CRATES_IO_REGISTRY_SOURCE:
            raise CascadeError(
                f"Locked {dep!r} source must be {CRATES_IO_REGISTRY_SOURCE!r}, got {entry['source']!r}"
            )
        if not is_sha256_hex(entry["checksum"]):
            raise CascadeError(
                f"Locked {dep!r} checksum is not a 64-hex SHA-256 string: {entry['checksum']!r}"
            )
        result[dep] = entry
    return result


def _find_rust_fn_span(content: str, fn_name: str) -> Tuple[int, int]:
    m_fn = re.search(rf"(?m)^fn\s+{re.escape(fn_name)}\s*\(\s*\)\s*\{{", content)
    if not m_fn:
        raise CascadeError(f"Could not locate Rust test function {fn_name!r}")
    start = m_fn.start()
    m_end = re.search(r"(?m)^\}\s*$", content[m_fn.end() :])
    if not m_end:
        raise CascadeError(f"Could not locate closing brace for {fn_name!r}")
    end = m_fn.end() + m_end.end()
    return start, end


def read_policy_test_pins(policy_test: Path) -> Dict[str, Dict[str, str]]:
    if not policy_test.is_file():
        raise CascadeError(f"Policy test file not found: {policy_test}")
    content = policy_test.read_text(encoding="utf-8")
    out: Dict[str, Dict[str, str]] = {}
    for dep in MANAGED_DEPS:
        pkg_meta = UPSTREAM_PACKAGES[dep]
        fn_name = pkg_meta["policy_test_fn"]
        direct = bool(pkg_meta["direct_in_cargo_toml"])
        start, end = _find_rust_fn_span(content, fn_name)
        body = content[start:end]

        m_exact = re.findall(r'Some\("=([0-9]+\.[0-9]+\.[0-9]+)"\)', body)
        m_plain = re.findall(r'Some\("([0-9]+\.[0-9]+\.[0-9]+)"\)', body)
        m_chk = re.findall(r'Some\("([0-9a-f]{64})"\)', body)
        expected_exact = 1 if direct else 0
        if len(m_exact) != expected_exact or len(m_plain) != 1 or len(m_chk) != 1:
            raise CascadeError(
                f"Unexpected assertion structure in {fn_name} ({policy_test}): "
                f"exact={m_exact}, plain={m_plain}, checksum={m_chk}"
            )
        if direct and m_exact[0] != m_plain[0]:
            raise CascadeError(
                f"Version mismatch inside {fn_name}: manifest={m_exact[0]!r} vs lock={m_plain[0]!r}"
            )
        out[dep] = {"version": m_plain[0], "checksum": m_chk[0]}
    return out


def apply_policy_test_pins(
    policy_test: Path, locked_packages: Dict[str, Dict[str, str]]
) -> None:
    content = policy_test.read_text(encoding="utf-8")
    updated = content

    for dep in MANAGED_DEPS:
        pkg_meta = UPSTREAM_PACKAGES[dep]
        fn_name = pkg_meta["policy_test_fn"]
        direct = bool(pkg_meta["direct_in_cargo_toml"])
        version = locked_packages[dep]["version"]
        checksum = locked_packages[dep]["checksum"]
        parse_semver(version)
        if not is_sha256_hex(checksum):
            raise CascadeError(f"Refusing non-SHA256 checksum for {dep!r}: {checksum!r}")

        start, end = _find_rust_fn_span(updated, fn_name)
        body = updated[start:end]

        if direct:
            body, c_exact = re.subn(
                r'Some\("=[0-9]+\.[0-9]+\.[0-9]+"\)',
                f'Some("={version}")',
                body,
            )
        else:
            c_exact = 0
        body, c_plain = re.subn(
            r'Some\("[0-9]+\.[0-9]+\.[0-9]+"\)',
            f'Some("{version}")',
            body,
        )
        body, c_chk = re.subn(
            r'Some\("[0-9a-f]{64}"\)',
            f'Some("{checksum}")',
            body,
        )
        expected_exact = 1 if direct else 0
        if c_exact != expected_exact or c_plain != 1 or c_chk != 1:
            raise CascadeError(
                f"Deterministic update failed in {fn_name}: exact={c_exact}, plain={c_plain}, checksum={c_chk}"
            )
        updated = updated[:start] + body + updated[end:]

    _atomic_write_preserving_mode(policy_test, updated)

    verified = read_policy_test_pins(policy_test)
    expected = {
        dep: {
            "version": locked_packages[dep]["version"],
            "checksum": locked_packages[dep]["checksum"],
        }
        for dep in MANAGED_DEPS
    }
    if verified != expected:
        raise CascadeError("Post-write verification of tests/release_dependency_policy.rs failed")


def render_interfaces_upstream_pins_block(
    locked_packages: Dict[str, Dict[str, str]]
) -> str:
    memoria_ver = locked_packages["memoria-core"]["version"]
    memoria_chk = locked_packages["memoria-core"]["checksum"]
    dactyl_ver = locked_packages["dactyl-db"]["version"]
    dactyl_chk = locked_packages["dactyl-db"]["checksum"]
    parse_semver(memoria_ver)
    parse_semver(dactyl_ver)
    if not is_sha256_hex(memoria_chk) or not is_sha256_hex(dactyl_chk):
        raise CascadeError("Refusing non-SHA256 checksum in INTERFACES.md upstream pin block")

    return "\n".join(
        [
            UPSTREAM_PINS_START_MARKER,
            "### Upstream Cascade Dependency Pins (`dactyl -> memoria -> decapod`)",
            "",
            (
                f"- **Canonical Upstream Driver:** `DecapodLabs/memoria` "
                f"(`memoria-core = \"={memoria_ver}\"`, verified against `memoria-ai` "
                f"crates.io parity and `DecapodLabs/memoria` GitHub Releases)"
            ),
            (
                f"- **Declared Transitive Substrate Pin:** `dactyl-db = \"={dactyl_ver}\"` "
                f"(transitive via `memoria-core` with zero direct `Cargo.toml` edge, resolved from `memoria-core` crates.io dependency metadata and "
                f"independently verified against `crates.io` and `DecapodLabs/dactyl` GitHub Releases)"
            ),
            "",
            "| Crate | Upstream Repository | Exact Pin | Verified `Cargo.lock` SHA-256 (`crates.io`) |",
            "| --- | --- | --- | --- |",
            f"| `memoria-core` | `DecapodLabs/memoria` | `={memoria_ver}` (direct `Cargo.toml`) | `{memoria_chk}` |",
            f"| `dactyl-db` | `DecapodLabs/dactyl` | `={dactyl_ver}` (transitive via `memoria-core`) | `{dactyl_chk}` |",
            UPSTREAM_PINS_END_MARKER,
        ]
    )


def _find_interfaces_upstream_pins_span(content: str, path: Path) -> Optional[Tuple[int, int]]:
    starts = [m.start() for m in re.finditer(re.escape(UPSTREAM_PINS_START_MARKER), content)]
    ends = [m.end() for m in re.finditer(re.escape(UPSTREAM_PINS_END_MARKER), content)]
    if not starts and not ends:
        return None
    if len(starts) != 1 or len(ends) != 1 or starts[0] >= ends[0]:
        raise CascadeError(
            f"Malformed upstream pin markers in {path}: "
            f"start_count={len(starts)}, end_count={len(ends)}"
        )
    return starts[0], ends[0]


def has_interfaces_upstream_pins_markers(interfaces_spec: Optional[Path]) -> bool:
    if interfaces_spec is None or not interfaces_spec.is_file():
        return False
    content = interfaces_spec.read_text(encoding="utf-8")
    return _find_interfaces_upstream_pins_span(content, interfaces_spec) is not None


def interfaces_upstream_pins_matches(
    interfaces_spec: Optional[Path], locked_packages: Dict[str, Dict[str, str]]
) -> bool:
    if interfaces_spec is None or not interfaces_spec.is_file():
        return True
    content = interfaces_spec.read_text(encoding="utf-8")
    span = _find_interfaces_upstream_pins_span(content, interfaces_spec)
    if span is None:
        return True
    start, end = span
    expected = render_interfaces_upstream_pins_block(locked_packages)
    return content[start:end] == expected


def apply_interfaces_upstream_pins(
    interfaces_spec: Optional[Path], locked_packages: Dict[str, Dict[str, str]]
) -> bool:
    """Update the bounded upstream pin block in INTERFACES.md if markers exist."""
    if interfaces_spec is None or not interfaces_spec.is_file():
        return False
    content = interfaces_spec.read_text(encoding="utf-8")
    span = _find_interfaces_upstream_pins_span(content, interfaces_spec)
    if span is None:
        return False
    start, end = span
    rendered = render_interfaces_upstream_pins_block(locked_packages)
    if content[start:end] == rendered:
        return False
    updated = content[:start] + rendered + content[end:]
    _atomic_write_preserving_mode(interfaces_spec, updated)

    if not interfaces_upstream_pins_matches(interfaces_spec, locked_packages):
        raise CascadeError(f"Post-write verification failed for {interfaces_spec}")
    return True


def run_cargo_update(cargo_bin: str, manifest_dir: Path) -> None:
    cmd = [cargo_bin, "update", "-p", "memoria-core"]
    proc = subprocess.run(
        cmd,
        cwd=str(manifest_dir),
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise CascadeError(
            f"Command {' '.join(cmd)!r} failed (exit {proc.returncode}): "
            f"{(proc.stderr or proc.stdout).strip()}"
        )


def resolve_bazel_bin(bazel_bin: Optional[str]) -> str:
    if bazel_bin:
        return bazel_bin
    for candidate in ("bazelisk", "bazel"):
        found = shutil.which(candidate)
        if found:
            return found
    raise CascadeError(
        "Requested --update-bazel-lock, but neither 'bazelisk' nor 'bazel' is available on PATH"
    )


def run_bazel_lock_update(bazel_bin: Optional[str], manifest_dir: Path) -> None:
    executable = resolve_bazel_bin(bazel_bin)
    cmd = [executable, "mod", "deps", "--lockfile_mode=update"]
    proc = subprocess.run(
        cmd,
        cwd=str(manifest_dir),
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise CascadeError(
            f"Command {' '.join(cmd)!r} failed (exit {proc.returncode}): "
            f"{(proc.stderr or proc.stdout).strip()}"
        )


# ---------------------------------------------------------------------------
# Independent upstream resolvers (Live GitHub + crates.io, or Fixture JSON)
# ---------------------------------------------------------------------------


def _discover_github_token() -> Optional[str]:
    for env_key in ("GITHUB_TOKEN", "GH_TOKEN"):
        val = (os.environ.get(env_key) or "").strip()
        if val:
            return val
    gh_path = shutil.which("gh")
    if not gh_path:
        return None
    try:
        proc = subprocess.run(
            [gh_path, "auth", "token"],
            check=False,
            capture_output=True,
            text=True,
            timeout=5,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            return proc.stdout.strip()
    except Exception:
        return None
    return None


class UpstreamResolver:
    def fetch_releases(self, repo: str) -> List[Dict[str, Any]]:
        raise NotImplementedError

    def fetch_release_by_tag(self, repo: str, tag: str) -> Optional[Dict[str, Any]]:
        raise NotImplementedError

    def fetch_crate_version(self, crate_name: str) -> Optional[str]:
        raise NotImplementedError

    def fetch_crate_version_info(
        self, crate_name: str, version: str
    ) -> Optional[Dict[str, Any]]:
        raise NotImplementedError

    def fetch_crate_dependencies(
        self, crate_name: str, version: str
    ) -> Optional[List[Dict[str, Any]]]:
        raise NotImplementedError


class LiveUpstreamResolver(UpstreamResolver):
    def __init__(
        self,
        github_api_base: str = GITHUB_API_BASE,
        crates_api_base: str = CRATES_API_BASE,
        token: Optional[str] = None,
        timeout: int = 20,
    ) -> None:
        self.github_api_base = github_api_base.rstrip("/")
        self.crates_api_base = crates_api_base.rstrip("/")
        self.token = token if token is not None else _discover_github_token()
        self.timeout = timeout

    def _github_headers(self) -> Dict[str, str]:
        headers = {
            "Accept": "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": USER_AGENT,
        }
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        return headers

    def _crates_headers(self) -> Dict[str, str]:
        return {"Accept": "application/json", "User-Agent": USER_AGENT}

    def _get_json(self, url: str, headers: Dict[str, str]) -> Any:
        req = urllib.request.Request(url, headers=headers, method="GET")
        with urllib.request.urlopen(req, timeout=self.timeout) as resp:
            return json.loads(resp.read().decode("utf-8"))

    def fetch_releases(self, repo: str) -> List[Dict[str, Any]]:
        url = f"{self.github_api_base}/repos/{repo}/releases?per_page=20"
        data = self._get_json(url, self._github_headers())
        if not isinstance(data, list):
            raise CascadeError(f"Unexpected GitHub releases payload for {repo}")
        return data

    def fetch_release_by_tag(self, repo: str, tag: str) -> Optional[Dict[str, Any]]:
        quoted_tag = urllib.parse.quote(tag, safe="")
        url = f"{self.github_api_base}/repos/{repo}/releases/tags/{quoted_tag}"
        try:
            data = self._get_json(url, self._github_headers())
        except urllib.error.HTTPError as exc:
            if exc.code == 404:
                return None
            raise
        if not isinstance(data, dict):
            raise CascadeError(f"Unexpected GitHub release payload for {repo}@{tag}")
        return data

    def fetch_crate_version(self, crate_name: str) -> Optional[str]:
        quoted = urllib.parse.quote(crate_name, safe="")
        url = f"{self.crates_api_base}/crates/{quoted}"
        try:
            data = self._get_json(url, self._crates_headers())
        except urllib.error.HTTPError as exc:
            if exc.code == 404:
                return None
            raise
        crate = data.get("crate") if isinstance(data, dict) else None
        if not isinstance(crate, dict):
            return None
        ver = crate.get("max_stable_version") or crate.get("max_version")
        return str(ver).strip() if ver else None

    def fetch_crate_version_info(
        self, crate_name: str, version: str
    ) -> Optional[Dict[str, Any]]:
        quoted_crate = urllib.parse.quote(crate_name, safe="")
        quoted_ver = urllib.parse.quote(version, safe="")
        url = f"{self.crates_api_base}/crates/{quoted_crate}/{quoted_ver}"
        try:
            data = self._get_json(url, self._crates_headers())
        except urllib.error.HTTPError as exc:
            if exc.code == 404:
                return None
            raise
        ver_obj = data.get("version") if isinstance(data, dict) else None
        if not isinstance(ver_obj, dict):
            return None
        return {
            "num": str(ver_obj.get("num") or "").strip(),
            "yanked": bool(ver_obj.get("yanked", False)),
            "checksum": str(ver_obj.get("checksum") or "").strip() or None,
        }

    def fetch_crate_dependencies(
        self, crate_name: str, version: str
    ) -> Optional[List[Dict[str, Any]]]:
        quoted_crate = urllib.parse.quote(crate_name, safe="")
        quoted_ver = urllib.parse.quote(version, safe="")
        url = f"{self.crates_api_base}/crates/{quoted_crate}/{quoted_ver}/dependencies"
        try:
            data = self._get_json(url, self._crates_headers())
        except urllib.error.HTTPError as exc:
            if exc.code == 404:
                return None
            raise
        deps = data.get("dependencies") if isinstance(data, dict) else None
        if not isinstance(deps, list):
            raise CascadeError(
                f"Unexpected crates.io dependencies payload for {crate_name}@{version}"
            )
        return deps


class FixtureUpstreamResolver(UpstreamResolver):
    """Offline deterministic resolver backed by --fixtures-json for unit tests."""

    def __init__(self, fixture_data: Dict[str, Any]) -> None:
        if not isinstance(fixture_data, dict):
            raise CascadeError("Fixtures JSON root must be an object")
        self.data = fixture_data

    @classmethod
    def from_path(cls, path: Path) -> "FixtureUpstreamResolver":
        try:
            raw = json.loads(path.read_text(encoding="utf-8"))
        except Exception as exc:
            raise CascadeError(f"Failed to load fixtures JSON {path}: {exc}") from exc
        return cls(raw)

    def fetch_releases(self, repo: str) -> List[Dict[str, Any]]:
        releases_map = self.data.get("releases") or {}
        entries = releases_map.get(repo, [])
        if not isinstance(entries, list):
            raise CascadeError(f"Fixture releases for {repo} must be a list")
        return entries

    def fetch_release_by_tag(self, repo: str, tag: str) -> Optional[Dict[str, Any]]:
        for rel in self.fetch_releases(repo):
            if isinstance(rel, dict) and str(rel.get("tag_name") or "").strip() == tag:
                return rel
        return None

    def fetch_crate_version(self, crate_name: str) -> Optional[str]:
        crates_map = self.data.get("crates") or {}
        val = crates_map.get(crate_name)
        if isinstance(val, dict):
            ver = val.get("max_stable_version") or val.get("max_version")
            return str(ver).strip() if ver is not None else None
        return str(val).strip() if val is not None else None

    def fetch_crate_version_info(
        self, crate_name: str, version: str
    ) -> Optional[Dict[str, Any]]:
        crate_versions = self.data.get("crate_versions") or {}
        per_crate = crate_versions.get(crate_name)
        if isinstance(per_crate, dict):
            entry = per_crate.get(version)
            if entry is None:
                return None
            if isinstance(entry, bool):
                return {"num": version, "yanked": not entry, "checksum": None}
            if isinstance(entry, dict):
                return {
                    "num": str(entry.get("num") or version).strip(),
                    "yanked": bool(entry.get("yanked", False)),
                    "checksum": str(entry.get("checksum") or "").strip() or None,
                }
            raise CascadeError(
                f"Invalid fixture crate_versions entry for {crate_name}@{version}"
            )

        crates_map = self.data.get("crates") or {}
        val = crates_map.get(crate_name)
        if isinstance(val, dict) and isinstance(val.get("versions"), dict):
            entry = val["versions"].get(version)
            if entry is None:
                return None
            if isinstance(entry, dict):
                return {
                    "num": str(entry.get("num") or version).strip(),
                    "yanked": bool(entry.get("yanked", False)),
                    "checksum": str(entry.get("checksum") or "").strip() or None,
                }
            return None

        max_ver = self.fetch_crate_version(crate_name)
        if max_ver == version:
            return {"num": version, "yanked": False, "checksum": None}
        return None

    def fetch_crate_dependencies(
        self, crate_name: str, version: str
    ) -> Optional[List[Dict[str, Any]]]:
        deps_map = self.data.get("dependencies") or {}
        key = f"{crate_name}@{version}"
        if key not in deps_map:
            return None
        entries = deps_map[key]
        if entries is None:
            return None
        if not isinstance(entries, list):
            raise CascadeError(f"Fixture dependencies for {key} must be a list")
        return entries


# ---------------------------------------------------------------------------
# Core evaluation & upgrade orchestration (memoria-core canonical driver)
# ---------------------------------------------------------------------------


def _extract_declared_dactyl_pin(
    dependencies: Optional[List[Dict[str, Any]]], memoria_version: str
) -> Tuple[Optional[str], Optional[str], List[str]]:
    """Extract exact `=X.Y.Z` dactyl-db dependency declared by memoria-core == M."""
    if dependencies is None:
        return (
            None,
            None,
            [
                f"memoria-core@{memoria_version}: crates.io dependency metadata unavailable"
            ],
        )

    normal_dactyl = [
        dep
        for dep in dependencies
        if isinstance(dep, dict)
        and str(dep.get("crate_id") or "").strip() == "dactyl-db"
        and str(dep.get("kind") or "normal").strip() in ("", "normal")
    ]
    if not normal_dactyl:
        return (
            None,
            None,
            [
                f"memoria-core@{memoria_version}: does not declare a normal 'dactyl-db' dependency on crates.io"
            ],
        )
    if len(normal_dactyl) > 1:
        reqs = [str(d.get("req") or "") for d in normal_dactyl]
        return (
            None,
            None,
            [
                f"memoria-core@{memoria_version}: ambiguous multiple normal 'dactyl-db' dependencies ({reqs})"
            ],
        )

    raw_req = str(normal_dactyl[0].get("req") or "").strip()
    exact_ver = parse_exact_req(raw_req)
    if exact_ver is None:
        return (
            None,
            raw_req,
            [
                f"memoria-core@{memoria_version}: 'dactyl-db' requirement {raw_req!r} is not an exact '=X.Y.Z' pin"
            ],
        )
    return exact_ver, raw_req, []


def evaluate_upstream(
    resolver: UpstreamResolver,
) -> Tuple[Dict[str, Dict[str, Any]], List[str]]:
    """Resolve memoria-core (M) first, then derive and verify dactyl-db (D) from M."""
    upstream: Dict[str, Dict[str, Any]] = {}
    blockers: List[str] = []

    # 1. Resolve canonical upstream driver: DecapodLabs/memoria (memoria-core == M).
    memoria_repo = UPSTREAM_PACKAGES["memoria-core"]["repo"]
    memoria_crates = UPSTREAM_PACKAGES["memoria-core"]["crates"]

    memoria_releases = resolver.fetch_releases(memoria_repo)
    memoria_latest = select_latest_stable_release(memoria_releases)
    memoria_tag = str(memoria_latest["tag_name"]) if memoria_latest else None
    memoria_ver = memoria_tag[1:] if memoria_tag else None
    memoria_published_at = memoria_latest.get("published_at") if memoria_latest else None

    memoria_crate_versions: Dict[str, Optional[str]] = {}
    memoria_crate_blockers: List[str] = []
    for crate_name in memoria_crates:
        cver = resolver.fetch_crate_version(crate_name)
        memoria_crate_versions[crate_name] = cver
        if cver is None:
            memoria_crate_blockers.append(f"{crate_name} (not published on crates.io)")
        elif not SEMVER_RE.fullmatch(cver):
            memoria_crate_blockers.append(
                f"{crate_name} (non-stable crates.io version {cver})"
            )
        elif memoria_ver and cver != memoria_ver:
            memoria_crate_blockers.append(
                f"{crate_name} (crates.io {cver} != GitHub release {memoria_ver})"
            )
        elif memoria_ver:
            vinfo = resolver.fetch_crate_version_info(crate_name, memoria_ver)
            if vinfo is None:
                memoria_crate_blockers.append(
                    f"{crate_name}@{memoria_ver} (version record missing on crates.io)"
                )
            elif vinfo.get("yanked", False):
                memoria_crate_blockers.append(
                    f"{crate_name}@{memoria_ver} (yanked on crates.io)"
                )

    memoria_blockers: List[str] = []
    if memoria_latest is None:
        memoria_blockers.append(
            f"memoria-core: no stable non-draft non-prerelease GitHub release found in {memoria_repo}"
        )
    if memoria_crate_blockers:
        memoria_blockers.append(
            f"memoria-core: crates.io parity incomplete: {', '.join(memoria_crate_blockers)}"
        )

    upstream["memoria-core"] = {
        "role": "canonical_driver",
        "repo": memoria_repo,
        "tag": memoria_tag,
        "version": memoria_ver,
        "published_at": memoria_published_at,
        "crates": memoria_crate_versions,
        "verified": len(memoria_blockers) == 0,
        "blockers": memoria_blockers,
    }
    blockers.extend(memoria_blockers)

    # 2. Resolve dactyl-db == D strictly from memoria-core == M dependencies, then
    #    independently verify dactyl-db == D on crates.io AND DecapodLabs/dactyl Releases.
    dactyl_repo = UPSTREAM_PACKAGES["dactyl-db"]["repo"]
    dactyl_ver: Optional[str] = None
    dactyl_req: Optional[str] = None
    dactyl_tag: Optional[str] = None
    dactyl_published_at: Optional[str] = None
    dactyl_crates_verified = False
    dactyl_release_verified = False
    dactyl_blockers: List[str] = []

    if memoria_ver is None or memoria_blockers:
        dactyl_blockers.append(
            "dactyl-db: waiting on verified memoria-core release before resolving lockstep dactyl-db pin"
        )
    else:
        deps = resolver.fetch_crate_dependencies("memoria-core", memoria_ver)
        dactyl_ver, dactyl_req, dep_blockers = _extract_declared_dactyl_pin(
            deps, memoria_ver
        )
        dactyl_blockers.extend(dep_blockers)

        if dactyl_ver is not None:
            dactyl_tag = f"v{dactyl_ver}"
            vinfo = resolver.fetch_crate_version_info("dactyl-db", dactyl_ver)
            if vinfo is None:
                dactyl_blockers.append(
                    f"dactyl-db: version {dactyl_ver} (required by memoria-core@{memoria_ver}) is not published on crates.io"
                )
            elif vinfo.get("num") != dactyl_ver:
                dactyl_blockers.append(
                    f"dactyl-db: crates.io version record mismatch ({vinfo.get('num')!r} != {dactyl_ver!r})"
                )
            elif vinfo.get("yanked", False):
                dactyl_blockers.append(
                    f"dactyl-db: version {dactyl_ver} (required by memoria-core@{memoria_ver}) is yanked on crates.io"
                )
            else:
                dactyl_crates_verified = True

            dactyl_rel = resolver.fetch_release_by_tag(dactyl_repo, dactyl_tag)
            if dactyl_rel is None:
                dactyl_blockers.append(
                    f"dactyl-db: GitHub release {dactyl_tag} (required by memoria-core@{memoria_ver}) not found in {dactyl_repo}"
                )
            elif not is_stable_release(dactyl_rel):
                dactyl_blockers.append(
                    f"dactyl-db: GitHub release {dactyl_tag} in {dactyl_repo} is draft/prerelease or non-stable"
                )
            else:
                dactyl_release_verified = True
                dactyl_published_at = dactyl_rel.get("published_at")

    upstream["dactyl-db"] = {
        "role": "derived_from_memoria_core",
        "derived_from_memoria_core": memoria_ver,
        "declared_req": dactyl_req,
        "repo": dactyl_repo,
        "tag": dactyl_tag,
        "version": dactyl_ver,
        "published_at": dactyl_published_at,
        "crates": {"dactyl-db": dactyl_ver if dactyl_crates_verified else None},
        "crates_io_verified": dactyl_crates_verified,
        "release_verified": dactyl_release_verified,
        "verified": len(dactyl_blockers) == 0,
        "blockers": dactyl_blockers,
    }
    blockers.extend(dactyl_blockers)

    return upstream, blockers


def _display_path(path: Path) -> str:
    try:
        return path.resolve().relative_to(REPO_ROOT.resolve()).as_posix()
    except ValueError:
        return str(path)


def run_cascade_upgrade(
    resolver: UpstreamResolver,
    *,
    cargo_toml: Path = DEFAULT_CARGO_TOML,
    cargo_lock: Path = DEFAULT_CARGO_LOCK,
    policy_test: Path = DEFAULT_POLICY_TEST,
    interfaces_spec: Optional[Path] = DEFAULT_INTERFACES_SPEC,
    cargo_bin: str = "cargo",
    update_bazel_lock: bool = False,
    bazel_bin: Optional[str] = None,
    apply: bool = False,
) -> Tuple[Dict[str, Any], int]:
    """Run independent verification and optionally apply manifest/lock/policy/spec updates."""
    direct_toml_pins = read_cargo_toml_pins(cargo_toml)
    previous_lock = read_cargo_lock_packages(cargo_lock)
    previous_policy = read_policy_test_pins(policy_test)
    previous_pins: Dict[str, str] = {
        dep: (
            direct_toml_pins[dep]
            if dep in direct_toml_pins
            else previous_lock[dep]["version"]
        )
        for dep in MANAGED_DEPS
    }

    upstream, upstream_blockers = evaluate_upstream(resolver)

    base_payload: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "checked_at": format_utc_now(),
        "upstream_driver": CANONICAL_UPSTREAM_DRIVER,
        "cargo_toml": _display_path(cargo_toml),
        "cargo_lock": _display_path(cargo_lock),
        "policy_test": _display_path(policy_test),
        "interfaces_spec": (
            _display_path(interfaces_spec)
            if interfaces_spec is not None and interfaces_spec.is_file()
            else None
        ),
        "applied": False,
        "bazel_lock_updated": False,
        "interfaces_spec_updated": False,
        "previous_pins": previous_pins,
        "previous_checksums": {
            dep: previous_lock[dep]["checksum"] for dep in MANAGED_DEPS
        },
        "upstream": upstream,
    }

    # 1. Fail closed if canonical memoria-core or its declared dactyl-db pin fails parity.
    if upstream_blockers:
        payload = dict(base_payload)
        payload.update(
            {
                "status": "waiting_on_upstream",
                "next_pins": previous_pins,
                "next_checksums": {
                    dep: previous_lock[dep]["checksum"] for dep in MANAGED_DEPS
                },
                "changes": {},
                "blockers": upstream_blockers,
            }
        )
        return payload, EXIT_WAITING_ON_UPSTREAM

    next_pins: Dict[str, str] = {
        dep: str(upstream[dep]["version"]) for dep in MANAGED_DEPS
    }

    # 2. Enforce strict monotonicity: refuse any downgrade below current Cargo.toml pins.
    downgrades: List[str] = []
    for dep in MANAGED_DEPS:
        cur = previous_pins[dep]
        nxt = next_pins[dep]
        if parse_semver(nxt) < parse_semver(cur):
            downgrades.append(f"{dep}: refusing downgrade from {cur} to {nxt}")

    if downgrades:
        payload = dict(base_payload)
        payload.update(
            {
                "status": "downgrade_refused",
                "next_pins": previous_pins,
                "next_checksums": {
                    dep: previous_lock[dep]["checksum"] for dep in MANAGED_DEPS
                },
                "changes": {},
                "downgrades": downgrades,
                "blockers": downgrades,
            }
        )
        return payload, EXIT_DOWNGRADE_REFUSED

    # 3. Compute changes (also detecting policy-test, lockfile, or INTERFACES.md pin-block drift).
    changes: Dict[str, Dict[str, str]] = {}
    for dep in MANAGED_DEPS:
        if (
            previous_pins[dep] != next_pins[dep]
            or previous_lock[dep]["version"] != next_pins[dep]
            or previous_policy[dep]["version"] != next_pins[dep]
            or previous_policy[dep]["checksum"] != previous_lock[dep]["checksum"]
        ):
            changes[dep] = {
                "from": previous_pins[dep],
                "to": next_pins[dep],
                "previous_checksum": previous_lock[dep]["checksum"],
            }

    interfaces_needs_sync = not interfaces_upstream_pins_matches(
        interfaces_spec, previous_lock
    )

    if not changes and not interfaces_needs_sync:
        payload = dict(base_payload)
        payload.update(
            {
                "status": "converged",
                "next_pins": next_pins,
                "next_checksums": {
                    dep: previous_lock[dep]["checksum"] for dep in MANAGED_DEPS
                },
                "changes": {},
                "blockers": [],
            }
        )
        return payload, EXIT_OK

    if not apply:
        payload = dict(base_payload)
        payload.update(
            {
                "status": "dry_run_update",
                "applied": False,
                "next_pins": next_pins,
                "next_checksums": {
                    dep: previous_lock[dep]["checksum"] for dep in MANAGED_DEPS
                },
                "changes": changes,
                "blockers": [],
            }
        )
        return payload, EXIT_OK

    # 4. Apply deterministically with full rollback safety if any step fails.
    orig_toml = cargo_toml.read_text(encoding="utf-8")
    orig_lock = cargo_lock.read_text(encoding="utf-8")
    orig_policy = policy_test.read_text(encoding="utf-8")
    bazel_lock_path = cargo_toml.parent / "MODULE.bazel.lock"
    orig_bazel_lock: Optional[bytes] = (
        bazel_lock_path.read_bytes()
        if update_bazel_lock and bazel_lock_path.is_file()
        else None
    )
    orig_interfaces: Optional[str] = (
        interfaces_spec.read_text(encoding="utf-8")
        if has_interfaces_upstream_pins_markers(interfaces_spec)
        and interfaces_spec is not None
        else None
    )

    bazel_lock_updated = False
    interfaces_spec_updated = False
    try:
        if changes:
            apply_cargo_toml_pins(cargo_toml, next_pins)
            run_cargo_update(cargo_bin, cargo_toml.parent)
            updated_lock = read_cargo_lock_packages(cargo_lock)
            for dep in MANAGED_DEPS:
                if updated_lock[dep]["version"] != next_pins[dep]:
                    raise CascadeError(
                        f"After cargo update, Cargo.lock resolved {dep!r} to "
                        f"{updated_lock[dep]['version']!r}, expected {next_pins[dep]!r}"
                    )
            apply_policy_test_pins(policy_test, updated_lock)
            if update_bazel_lock:
                run_bazel_lock_update(bazel_bin, cargo_toml.parent)
                bazel_lock_updated = True
        else:
            updated_lock = previous_lock

        interfaces_spec_updated = apply_interfaces_upstream_pins(
            interfaces_spec, updated_lock
        )
    except Exception:
        _atomic_write_preserving_mode(cargo_toml, orig_toml)
        _atomic_write_preserving_mode(cargo_lock, orig_lock)
        _atomic_write_preserving_mode(policy_test, orig_policy)
        if orig_bazel_lock is not None and bazel_lock_path.is_file():
            _atomic_write_bytes_preserving_mode(bazel_lock_path, orig_bazel_lock)
        if orig_interfaces is not None and interfaces_spec is not None and interfaces_spec.is_file():
            _atomic_write_preserving_mode(interfaces_spec, orig_interfaces)
        raise

    for dep in changes:
        changes[dep]["next_checksum"] = updated_lock[dep]["checksum"]

    payload = dict(base_payload)
    payload.update(
        {
            "status": "updated",
            "applied": True,
            "bazel_lock_updated": bazel_lock_updated,
            "interfaces_spec_updated": interfaces_spec_updated,
            "next_pins": next_pins,
            "next_checksums": {
                dep: updated_lock[dep]["checksum"] for dep in MANAGED_DEPS
            },
            "changes": changes,
            "blockers": [],
        }
    )
    return payload, EXIT_OK


def render_markdown_summary(result: Dict[str, Any]) -> str:
    status = result.get("status", "unknown")
    prev_pins = result.get("previous_pins") or {}
    next_pins = result.get("next_pins") or {}
    prev_chks = result.get("previous_checksums") or {}
    next_chks = result.get("next_checksums") or {}
    changes = result.get("changes") or {}
    blockers = result.get("blockers") or []

    lines: List[str] = [
        "## Decapod Upstream Dependency Cascade Evaluation",
        "",
        f"- **Status:** `{status}`",
        f"- **Canonical Upstream Driver:** `{result.get('upstream_driver', CANONICAL_UPSTREAM_DRIVER)}` (`dactyl -> memoria -> decapod`)",
        f"- **Applied:** `{str(bool(result.get('applied'))).lower()}`",
        f"- **Bazel Lock Updated:** `{str(bool(result.get('bazel_lock_updated'))).lower()}`",
        f"- **INTERFACES.md Updated:** `{str(bool(result.get('interfaces_spec_updated'))).lower()}`",
        "",
    ]

    if blockers:
        lines.append("### Blockers")
        lines.append("")
        for item in blockers:
            lines.append(f"- {item}")
        lines.append("")

    lines.extend(
        [
            "### Managed Registry Dependencies",
            "",
            "| Crate | Previous | Resolved | Changed | Verified Checksum |",
            "| --- | --- | --- | --- | --- |",
        ]
    )
    for dep in ("memoria-core", "dactyl-db"):
        p = prev_pins.get(dep, "")
        n = next_pins.get(dep, "")
        changed = "yes" if dep in changes else "no"
        chk = next_chks.get(dep) or prev_chks.get(dep, "")
        lines.append(f"| `{dep}` | `={p}` | `={n}` | {changed} | `{chk}` |")
    lines.append("")
    return "\n".join(lines)


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Enforce the canonical dactyl -> memoria -> decapod dependency cascade: "
            "verify latest stable memoria-core (with memoria-ai parity), derive its exact "
            "declared dactyl-db pin, verify dactyl-db parity on crates.io and GitHub Releases, "
            "and deterministically synchronize Cargo.toml, Cargo.lock, "
            "tests/release_dependency_policy.rs, optional MODULE.bazel.lock, and "
            ".decapod/managed/specs/INTERFACES.md."
        )
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--dry-run",
        action="store_true",
        default=False,
        help="Evaluate upstream releases and print planned updates without editing files (default).",
    )
    mode.add_argument(
        "--apply",
        action="store_true",
        default=False,
        help="Apply Cargo.toml, Cargo.lock, policy test, optional Bazel lock, and INTERFACES.md updates when ready.",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        default=False,
        help="Emit structured JSON output on stdout.",
    )
    parser.add_argument(
        "--cargo-toml",
        type=Path,
        default=DEFAULT_CARGO_TOML,
        help=f"Path to Cargo.toml (default: {DEFAULT_CARGO_TOML})",
    )
    parser.add_argument(
        "--cargo-lock",
        type=Path,
        default=DEFAULT_CARGO_LOCK,
        help=f"Path to Cargo.lock (default: {DEFAULT_CARGO_LOCK})",
    )
    parser.add_argument(
        "--policy-test",
        type=Path,
        default=DEFAULT_POLICY_TEST,
        help=f"Path to release_dependency_policy.rs (default: {DEFAULT_POLICY_TEST})",
    )
    parser.add_argument(
        "--interfaces-spec",
        type=Path,
        default=DEFAULT_INTERFACES_SPEC,
        help=f"Path to INTERFACES.md carrying bounded upstream pin markers (default: {DEFAULT_INTERFACES_SPEC})",
    )
    parser.add_argument(
        "--cargo-bin",
        default="cargo",
        help="Cargo executable to run `cargo update -p memoria-core` (default: cargo).",
    )
    parser.add_argument(
        "--update-bazel-lock",
        action="store_true",
        default=False,
        help="Run `bazelisk mod deps --lockfile_mode=update` (or `bazel`) after updating Cargo.lock.",
    )
    parser.add_argument(
        "--bazel-bin",
        default=None,
        help="Explicit Bazelisk/Bazel executable used with --update-bazel-lock (default: auto-detect bazelisk then bazel).",
    )
    parser.add_argument(
        "--fixtures-json",
        type=Path,
        default=None,
        help="Path to offline JSON fixture replacing live GitHub/crates.io API queries.",
    )
    parser.add_argument(
        "--github-api-base",
        default=os.environ.get("GITHUB_API_BASE") or GITHUB_API_BASE,
        help=f"GitHub API base URL (default: {GITHUB_API_BASE})",
    )
    parser.add_argument(
        "--crates-api-base",
        default=os.environ.get("CRATES_API_BASE") or CRATES_API_BASE,
        help=f"crates.io API base URL (default: {CRATES_API_BASE})",
    )
    parser.add_argument(
        "--summary-file",
        type=Path,
        default=None,
        help="Optional Markdown file path (e.g. $GITHUB_STEP_SUMMARY) to append a summary.",
    )
    return parser


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    try:
        if args.fixtures_json is not None:
            resolver: UpstreamResolver = FixtureUpstreamResolver.from_path(
                args.fixtures_json
            )
        else:
            resolver = LiveUpstreamResolver(
                github_api_base=args.github_api_base,
                crates_api_base=args.crates_api_base,
            )

        result, exit_code = run_cascade_upgrade(
            resolver,
            cargo_toml=args.cargo_toml,
            cargo_lock=args.cargo_lock,
            policy_test=args.policy_test,
            interfaces_spec=args.interfaces_spec,
            cargo_bin=args.cargo_bin,
            update_bazel_lock=bool(args.update_bazel_lock),
            bazel_bin=args.bazel_bin,
            apply=bool(args.apply),
        )
    except Exception as exc:
        err_payload = {
            "schema_version": SCHEMA_VERSION,
            "checked_at": format_utc_now(),
            "status": "error",
            "applied": False,
            "error": str(exc),
        }
        if args.json:
            print(json.dumps(err_payload, indent=2, sort_keys=True))
        else:
            print(f"error: {exc}", file=sys.stderr)
        return EXIT_ERROR

    if args.summary_file is not None:
        summary_md = render_markdown_summary(result)
        with args.summary_file.open("a", encoding="utf-8") as handle:
            handle.write(summary_md)
            if not summary_md.endswith("\n"):
                handle.write("\n")

    if args.json:
        print(json.dumps(result, indent=2, sort_keys=True))
    else:
        print(render_markdown_summary(result), end="")

    return exit_code


if __name__ == "__main__":
    sys.exit(main())
