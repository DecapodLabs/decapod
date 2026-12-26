#!/usr/bin/env python3
"""Downstream Dependency Cascade Receiver & Auto-Upgrader for DecapodLabs/decapod.

Independently queries crates.io and GitHub Releases for the latest stable
(non-draft, non-prerelease) release of:
  - ``memoria-core`` (``DecapodLabs/memoria``, verifying ``memoria-ai`` crates.io parity;
    ``dactyl-db`` is managed transitively through ``memoria-core`` under the inverted crate graph)

Zero trust in external ``repository_dispatch`` payloads.
Enforces strict monotonicity (downgrade refusal -> exit 4, zero edits),
upstream completeness (missing GitHub Release or crates.io skew -> exit 3, zero edits),
and idempotency (already-converged pins -> exit 0, ``status: "converged"``, zero edits).

With ``--apply``:
  1. Updates exact registry pins in ``Cargo.toml`` (preserving feature lists).
  2. Runs ``cargo update -p memoria-core`` to refresh ``Cargo.lock``
     and verifies the exact crates.io registry source + 64-hex SHA-256 checksums
     (including transitive ``dactyl-db``).
  3. Synchronizes the exact version and checksum assertions in
     ``tests/release_dependency_policy.rs``.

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

SCHEMA_VERSION = "decapod.cascade_upgrade.v1"
USER_AGENT = "DecapodLabs-Decapod-Cascade/1.0 (+https://github.com/DecapodLabs/decapod)"

GITHUB_API_BASE = "https://api.github.com"
CRATES_API_BASE = "https://crates.io/api/v1"
CRATES_IO_REGISTRY_SOURCE = "registry+https://github.com/rust-lang/crates.io-index"

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
DEFAULT_CARGO_TOML = REPO_ROOT / "Cargo.toml"
DEFAULT_CARGO_LOCK = REPO_ROOT / "Cargo.lock"
DEFAULT_POLICY_TEST = REPO_ROOT / "tests" / "release_dependency_policy.rs"

EXIT_OK = 0
EXIT_ERROR = 1
EXIT_WAITING_ON_UPSTREAM = 3
EXIT_DOWNGRADE_REFUSED = 4

SEMVER_RE = re.compile(r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")

MANAGED_DEPS: Tuple[str, ...] = ("memoria-core",)
TRANSITIVE_LOCK_DEPS: Tuple[str, ...] = ("dactyl-db",)

UPSTREAM_PACKAGES: Dict[str, Dict[str, Any]] = {
    "memoria-core": {
        "repo": "DecapodLabs/memoria",
        "crates": ["memoria-core", "memoria-ai"],
        "policy_test_fn": "memoria_core_release_uses_registry_version_and_matching_lockfile",
    },
}

TRANSITIVE_POLICY_TEST_FNS: Dict[str, str] = {
    "dactyl-db": "dactyl_release_uses_registry_version_and_matching_lockfile",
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


# ---------------------------------------------------------------------------
# Cargo.toml, Cargo.lock, and tests/release_dependency_policy.rs parsers/updaters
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

    pins: Dict[str, str] = {}
    for dep in MANAGED_DEPS:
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
    for dep in MANAGED_DEPS:
        parse_semver(next_pins[dep])
    content = cargo_toml.read_text(encoding="utf-8")
    body_start, body_end = _find_dependencies_section(content)
    section = content[body_start:body_end]

    updated_section = section
    for dep in MANAGED_DEPS:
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
    if verified != {dep: next_pins[dep] for dep in MANAGED_DEPS}:
        raise CascadeError("Post-write verification of Cargo.toml failed")


def read_cargo_lock_packages(cargo_lock: Path) -> Dict[str, Dict[str, str]]:
    """Read canonical registry version, source, and SHA-256 checksum from Cargo.lock."""
    if not cargo_lock.is_file():
        raise CascadeError(f"Cargo.lock not found: {cargo_lock}")
    text = cargo_lock.read_text(encoding="utf-8")

    blocks = re.split(r"(?m)^\[\[package\]\]\s*$", text)
    tracked = MANAGED_DEPS + TRANSITIVE_LOCK_DEPS
    found: Dict[str, List[Dict[str, str]]] = {dep: [] for dep in tracked}

    for block in blocks[1:]:
        # Stop at next non-package table if any.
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
    for dep in tracked:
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
        fn_name = UPSTREAM_PACKAGES[dep]["policy_test_fn"]
        start, end = _find_rust_fn_span(content, fn_name)
        body = content[start:end]

        m_exact = re.findall(r'Some\("=([0-9]+\.[0-9]+\.[0-9]+)"\)', body)
        m_plain = re.findall(r'Some\("([0-9]+\.[0-9]+\.[0-9]+)"\)', body)
        m_chk = re.findall(r'Some\("([0-9a-f]{64})"\)', body)
        if len(m_exact) != 1 or len(m_plain) != 1 or len(m_chk) != 1:
            raise CascadeError(
                f"Unexpected assertion structure in {fn_name} ({policy_test}): "
                f"exact={m_exact}, plain={m_plain}, checksum={m_chk}"
            )
        if m_exact[0] != m_plain[0]:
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
        fn_name = UPSTREAM_PACKAGES[dep]["policy_test_fn"]
        version = locked_packages[dep]["version"]
        checksum = locked_packages[dep]["checksum"]
        parse_semver(version)
        if not is_sha256_hex(checksum):
            raise CascadeError(f"Refusing non-SHA256 checksum for {dep!r}: {checksum!r}")

        start, end = _find_rust_fn_span(updated, fn_name)
        body = updated[start:end]

        body, c_exact = re.subn(
            r'Some\("=[0-9]+\.[0-9]+\.[0-9]+"\)',
            f'Some("={version}")',
            body,
        )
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
        if c_exact != 1 or c_plain != 1 or c_chk != 1:
            raise CascadeError(
                f"Deterministic update failed in {fn_name}: exact={c_exact}, plain={c_plain}, checksum={c_chk}"
            )
        updated = updated[:start] + body + updated[end:]

    for dep, fn_name in TRANSITIVE_POLICY_TEST_FNS.items():
        if dep not in locked_packages:
            continue
        version = locked_packages[dep]["version"]
        checksum = locked_packages[dep]["checksum"]
        parse_semver(version)
        if not is_sha256_hex(checksum):
            raise CascadeError(f"Refusing non-SHA256 checksum for {dep!r}: {checksum!r}")
        start, end = _find_rust_fn_span(updated, fn_name)
        body = updated[start:end]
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
        if c_plain != 1 or c_chk != 1:
            raise CascadeError(
                f"Deterministic transitive update failed in {fn_name}: plain={c_plain}, checksum={c_chk}"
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

    def fetch_crate_version(self, crate_name: str) -> Optional[str]:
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

    def fetch_crate_version(self, crate_name: str) -> Optional[str]:
        quoted = urllib.parse.quote(crate_name, safe="")
        url = f"{self.crates_api_base}/crates/{quoted}"
        headers = {"Accept": "application/json", "User-Agent": USER_AGENT}
        try:
            data = self._get_json(url, headers)
        except urllib.error.HTTPError as exc:
            if exc.code == 404:
                return None
            raise
        crate = data.get("crate") if isinstance(data, dict) else None
        if not isinstance(crate, dict):
            return None
        ver = crate.get("max_stable_version") or crate.get("max_version")
        return str(ver).strip() if ver else None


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

    def fetch_crate_version(self, crate_name: str) -> Optional[str]:
        crates_map = self.data.get("crates") or {}
        val = crates_map.get(crate_name)
        return str(val).strip() if val is not None else None


# ---------------------------------------------------------------------------
# Core evaluation & upgrade orchestration
# ---------------------------------------------------------------------------


def evaluate_upstream(resolver: UpstreamResolver) -> Tuple[Dict[str, Dict[str, Any]], List[str]]:
    upstream: Dict[str, Dict[str, Any]] = {}
    blockers: List[str] = []

    for dep in MANAGED_DEPS:
        spec = UPSTREAM_PACKAGES[dep]
        repo = spec["repo"]
        crates = spec["crates"]

        releases = resolver.fetch_releases(repo)
        latest = select_latest_stable_release(releases)
        tag = str(latest["tag_name"]) if latest else None
        version = tag[1:] if tag else None
        published_at = latest.get("published_at") if latest else None

        crate_versions: Dict[str, Optional[str]] = {}
        crate_blockers: List[str] = []
        for crate_name in crates:
            cver = resolver.fetch_crate_version(crate_name)
            crate_versions[crate_name] = cver
            if cver is None:
                crate_blockers.append(f"{crate_name} (not published on crates.io)")
            elif not SEMVER_RE.fullmatch(cver):
                crate_blockers.append(f"{crate_name} (non-stable crates.io version {cver})")
            elif version and cver != version:
                crate_blockers.append(
                    f"{crate_name} (crates.io {cver} != GitHub release {version})"
                )

        dep_blockers: List[str] = []
        if latest is None:
            dep_blockers.append(f"{dep}: no stable non-draft non-prerelease GitHub release found in {repo}")
        if crate_blockers:
            dep_blockers.append(
                f"{dep}: crates.io parity incomplete: {', '.join(crate_blockers)}"
            )

        upstream[dep] = {
            "repo": repo,
            "tag": tag,
            "version": version,
            "published_at": published_at,
            "crates": crate_versions,
            "verified": len(dep_blockers) == 0,
            "blockers": dep_blockers,
        }
        blockers.extend(dep_blockers)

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
    cargo_bin: str = "cargo",
    apply: bool = False,
) -> Tuple[Dict[str, Any], int]:
    """Run independent verification and optionally apply manifest/lock/policy updates."""
    previous_pins = read_cargo_toml_pins(cargo_toml)
    previous_lock = read_cargo_lock_packages(cargo_lock)
    previous_policy = read_policy_test_pins(policy_test)

    upstream, upstream_blockers = evaluate_upstream(resolver)

    base_payload: Dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "checked_at": format_utc_now(),
        "cargo_toml": _display_path(cargo_toml),
        "cargo_lock": _display_path(cargo_lock),
        "policy_test": _display_path(policy_test),
        "applied": False,
        "previous_pins": previous_pins,
        "previous_checksums": {dep: previous_lock[dep]["checksum"] for dep in MANAGED_DEPS},
        "upstream": upstream,
    }

    # 1. Fail closed if any upstream package is incomplete or skewed on crates.io.
    if upstream_blockers:
        payload = dict(base_payload)
        payload.update(
            {
                "status": "waiting_on_upstream",
                "next_pins": previous_pins,
                "next_checksums": {dep: previous_lock[dep]["checksum"] for dep in MANAGED_DEPS},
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
                "next_checksums": {dep: previous_lock[dep]["checksum"] for dep in MANAGED_DEPS},
                "changes": {},
                "downgrades": downgrades,
                "blockers": downgrades,
            }
        )
        return payload, EXIT_DOWNGRADE_REFUSED

    # 3. Compute changes (also detecting policy-test/lockfile drift against target pins).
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

    if not changes:
        payload = dict(base_payload)
        payload.update(
            {
                "status": "converged",
                "next_pins": next_pins,
                "next_checksums": {dep: previous_lock[dep]["checksum"] for dep in MANAGED_DEPS},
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
                "next_checksums": {dep: previous_lock[dep]["checksum"] for dep in MANAGED_DEPS},
                "changes": changes,
                "blockers": [],
            }
        )
        return payload, EXIT_OK

    # 4. Apply deterministically with rollback safety if cargo update or verification fails.
    orig_toml = cargo_toml.read_text(encoding="utf-8")
    orig_lock = cargo_lock.read_text(encoding="utf-8")
    orig_policy = policy_test.read_text(encoding="utf-8")
    try:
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
    except Exception:
        _atomic_write_preserving_mode(cargo_toml, orig_toml)
        _atomic_write_preserving_mode(cargo_lock, orig_lock)
        _atomic_write_preserving_mode(policy_test, orig_policy)
        raise

    for dep in changes:
        changes[dep]["next_checksum"] = updated_lock[dep]["checksum"]

    payload = dict(base_payload)
    payload.update(
        {
            "status": "updated",
            "applied": True,
            "next_pins": next_pins,
            "next_checksums": {dep: updated_lock[dep]["checksum"] for dep in MANAGED_DEPS},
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
        f"- **Applied:** `{str(bool(result.get('applied'))).lower()}`",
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
    for dep in MANAGED_DEPS:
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
            "Independently verify crates.io and GitHub Releases for memoria-core "
            "(with transitive dactyl-db lock verification), and deterministically "
            "synchronize Cargo.toml, Cargo.lock, and tests/release_dependency_policy.rs."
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
        help="Apply Cargo.toml, Cargo.lock, and tests/release_dependency_policy.rs updates when ready.",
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
        "--cargo-bin",
        default="cargo",
        help="Cargo executable to run `cargo update -p memoria-core` (default: cargo).",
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
            resolver: UpstreamResolver = FixtureUpstreamResolver.from_path(args.fixtures_json)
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
            cargo_bin=args.cargo_bin,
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
