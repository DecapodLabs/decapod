#!/usr/bin/env python3
"""Permanent multi-channel release convergence, dependency eligibility, stale-cache,
and controller-contract verifier for Decapod (#2675).

Never mistakes a successful native GitHub Release for full publication across all
supported channels (crates.io, Cargo Binstall, GitHub Releases, Homebrew,
Nix/Cachix, and GHCR). Exits 0 only when every required channel converges on the
exact target version with verified integrity digests and zero stale shadowed
controller conflicts.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import urllib.error
import urllib.request
from typing import Any

try:
    import tomllib  # type: ignore[import-not-found]
except ModuleNotFoundError:  # Python 3.9 / 3.10 stdlib fallback
    tomllib = None

TARGETS = (
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
)

GHCR_VARIANTS = ("debian", "alpine")
GHCR_ARCHES = ("linux/amd64", "linux/arm64")
SEMVER_RE = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$")
HEX64_RE = re.compile(r"^[0-9a-f]{64}$")
AGENTS_RELEASE_RE = re.compile(r"<!--\s*decapod-release:\s*([0-9]+\.[0-9]+\.[0-9]+)\s*-->")
DECAPOD_VERSION_RE = re.compile(r"Decapod version:\s*([0-9]+\.[0-9]+\.[0-9]+)")


def sparse_index_path(crate_name: str) -> str:
    lower = crate_name.lower()
    if len(lower) == 1:
        return f"1/{lower}"
    if len(lower) == 2:
        return f"2/{lower}"
    if len(lower) == 3:
        return f"3/{lower[0]}/{lower}"
    return f"{lower[0:2]}/{lower[2:4]}/{lower}"


def http_get_text(url: str, headers: dict[str, str] | None = None, timeout: int = 20) -> tuple[int, str]:
    req_headers = {"User-Agent": "decapod-release-convergence/1.0"}
    if headers:
        req_headers.update(headers)
    req = urllib.request.Request(url, headers=req_headers, method="GET")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.status, resp.read().decode("utf-8", errors="replace")
    except urllib.error.HTTPError as err:
        return err.code, err.read().decode("utf-8", errors="replace")
    except Exception as exc:  # noqa: BLE001
        if "TLSV1_ALERT_PROTOCOL_VERSION" in str(exc) and shutil.which("curl"):
            cmd = ["curl", "-sS", "-L", "--max-time", str(timeout), "-w", "\n%{http_code}"]
            for k, v in req_headers.items():
                cmd.extend(["-H", f"{k}: {v}"])
            cmd.append(url)
            proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
            if proc.returncode == 0 and "\n" in proc.stdout:
                body, code_str = proc.stdout.rsplit("\n", 1)
                if code_str.strip().isdigit():
                    return int(code_str.strip()), body
        return 0, str(exc)


def http_head_status(url: str, timeout: int = 20) -> int:
    req = urllib.request.Request(
        url,
        headers={"User-Agent": "decapod-release-convergence/1.0"},
        method="HEAD",
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.status
    except urllib.error.HTTPError as err:
        return err.code
    except Exception:  # noqa: BLE001
        return 0


def parse_sha256_file(text: str, expected_name: str) -> str | None:
    for line in text.splitlines():
        parts = line.strip().split()
        if len(parts) == 2 and HEX64_RE.fullmatch(parts[0]):
            fname = parts[1].lstrip("*")
            if fname == expected_name:
                return parts[0]
    return None


def parse_homebrew_formula(formula: str) -> tuple[str | None, dict[str, str]]:
    ver_match = re.search(r'^\s*version\s+"([^"]+)"\s*$', formula, re.M)
    version = ver_match.group(1) if ver_match else None
    digests: dict[str, str] = {}
    for target in TARGETS:
        pat = re.compile(
            rf'decapod-{re.escape(target)}\.tar\.xz"\s+sha256\s+"([0-9a-f]{{64}})"',
            re.S,
        )
        m = pat.search(formula)
        if m:
            digests[target] = m.group(1)
    return version, digests


def evaluate_convergence(
    version: str,
    snapshot: dict[str, Any],
    *,
    require_local: bool = False,
) -> dict[str, Any]:
    findings: list[dict[str, Any]] = []
    channels: dict[str, dict[str, Any]] = {}

    def add_finding(code: str, channel: str, detail: str) -> None:
        findings.append({"code": code, "channel": channel, "detail": detail})

    if not SEMVER_RE.fullmatch(version):
        add_finding("INVALID_TARGET_VERSION", "meta", f"Expected stable X.Y.Z semver, got {version!r}")

    # 1. crates.io + published registry dependency eligibility
    crates = snapshot.get("crates_io") or {}
    crates_versions = [
        row for row in (crates.get("versions") or [])
        if isinstance(row, dict)
    ]
    exact_crate = next(
        (row for row in crates_versions if row.get("vers") == version),
        None,
    )
    crates_latest = crates.get("max_version")
    if not exact_crate:
        add_finding(
            "DISTRIBUTION_VERSION_DIVERGENCE",
            "crates_io",
            f"crates.io lacks decapod {version} (max observed={crates_latest!r})",
        )
    elif exact_crate.get("yanked") is True:
        add_finding(
            "CRATES_VERSION_YANKED",
            "crates_io",
            f"crates.io decapod {version} is yanked",
        )

    unpublished_deps: list[str] = []
    for dep in crates.get("dependencies") or []:
        if not isinstance(dep, dict):
            continue
        dep_name = str(dep.get("name", ""))
        dep_ver = str(dep.get("version", ""))
        if dep.get("git_or_path"):
            unpublished_deps.append(f"{dep_name}@{dep_ver} (git/path source)")
        elif not dep.get("published"):
            unpublished_deps.append(f"{dep_name}@{dep_ver} (absent from crates.io sparse index)")
    if unpublished_deps:
        add_finding(
            "UNPUBLISHED_REGISTRY_DEPENDENCY",
            "crates_io",
            "Unpublishable dependencies detected: " + ", ".join(unpublished_deps),
        )
    channels["crates_io"] = {
        "status": "pass"
        if exact_crate and not exact_crate.get("yanked") and not unpublished_deps
        else "fail",
        "expected_version": version,
        "max_version": crates_latest,
        "exact_present": bool(exact_crate and not exact_crate.get("yanked")),
        "unpublished_dependencies": unpublished_deps,
    }

    # 2. GitHub Releases native archives & checksums
    gh_rel = snapshot.get("github_releases") or {}
    gh_tag = gh_rel.get("tag_name")
    gh_assets: dict[str, dict[str, Any]] = gh_rel.get("assets") or {}
    gh_sha_by_target: dict[str, str] = {}
    gh_missing: list[str] = []
    if gh_tag != f"v{version}" or gh_rel.get("draft") or gh_rel.get("prerelease"):
        add_finding(
            "GITHUB_RELEASE_MISSING",
            "github_releases",
            f"Expected published non-draft release v{version}, got tag={gh_tag!r}",
        )
    for target in TARGETS:
        tar_name = f"decapod-{target}.tar.xz"
        sha_name = f"{tar_name}.sha256"
        tar_info = gh_assets.get(tar_name)
        sha_info = gh_assets.get(sha_name)
        if not tar_info or not sha_info:
            gh_missing.append(tar_name)
            continue
        sha_val = str(sha_info.get("sha256") or "")
        asset_digest = str(tar_info.get("sha256") or "")
        if not HEX64_RE.fullmatch(sha_val):
            add_finding(
                "GITHUB_CHECKSUM_INVALID",
                "github_releases",
                f"Invalid SHA-256 in {sha_name}: {sha_val!r}",
            )
            continue
        if asset_digest and asset_digest != sha_val:
            add_finding(
                "GITHUB_CHECKSUM_MISMATCH",
                "github_releases",
                f"Asset digest for {tar_name} ({asset_digest}) != {sha_name} ({sha_val})",
            )
            continue
        gh_sha_by_target[target] = sha_val
    if "dist-manifest.json" not in gh_assets:
        gh_missing.append("dist-manifest.json")
    if gh_missing:
        add_finding(
            "GITHUB_RELEASE_INCOMPLETE",
            "github_releases",
            "Missing GitHub Release assets: " + ", ".join(gh_missing),
        )
    channels["github_releases"] = {
        "status": "pass"
        if gh_tag == f"v{version}"
        and not gh_rel.get("draft")
        and not gh_rel.get("prerelease")
        and not gh_missing
        and len(gh_sha_by_target) == len(TARGETS)
        else "fail",
        "tag_name": gh_tag,
        "verified_targets": sorted(gh_sha_by_target.keys()),
        "missing_assets": gh_missing,
    }

    # 3. Cargo Binstall metadata & URL reachability
    binstall = snapshot.get("cargo_binstall") or {}
    pkg_url = str(binstall.get("pkg_url") or "")
    bin_dir = str(binstall.get("bin_dir") or "")
    pkg_fmt = str(binstall.get("pkg_fmt") or "")
    binstall_ok = (
        "{ repo }/releases/download/v{ version }/{ name }-{ target }.tar.xz" == pkg_url
        and "{ name }-{ target }/{ bin }{ binary-ext }" == bin_dir
        and pkg_fmt == "txz"
    )
    if not binstall_ok:
        add_finding(
            "BINSTALL_METADATA_INVALID",
            "cargo_binstall",
            f"Cargo.toml [package.metadata.binstall] must match cargo-dist archive layout (got pkg_url={pkg_url!r}, bin_dir={bin_dir!r}, pkg_fmt={pkg_fmt!r})",
        )
    if channels["crates_io"]["status"] != "pass":
        add_finding(
            "BINSTALL_REGISTRY_DIVERGENCE",
            "cargo_binstall",
            f"cargo-binstall cannot resolve decapod@{version} while crates.io lacks {version}",
        )
    binstall_missing_urls = [
        t for t in TARGETS if not (binstall.get("reachable_targets") or {}).get(t)
    ]
    if binstall_missing_urls:
        add_finding(
            "BINSTALL_ARCHIVE_UNREACHABLE",
            "cargo_binstall",
            "Unreachable cargo-binstall archives: " + ", ".join(binstall_missing_urls),
        )
    channels["cargo_binstall"] = {
        "status": "pass"
        if binstall_ok and channels["crates_io"]["status"] == "pass" and not binstall_missing_urls
        else "fail",
        "metadata_valid": binstall_ok,
        "unreachable_targets": binstall_missing_urls,
    }

    # 4. Homebrew Tap formula parity
    brew = snapshot.get("homebrew") or {}
    brew_ver = brew.get("version")
    brew_shas: dict[str, str] = brew.get("sha256_by_target") or {}
    brew_mismatches: list[str] = []
    if brew_ver != version:
        add_finding(
            "HOMEBREW_VERSION_DIVERGENCE",
            "homebrew",
            f"Homebrew Formula/decapod.rb is at {brew_ver!r}, expected {version!r}",
        )
    for target in TARGETS:
        got = brew_shas.get(target)
        want = gh_sha_by_target.get(target)
        if not got or not HEX64_RE.fullmatch(str(got)):
            brew_mismatches.append(f"{target}:missing")
        elif want and got != want:
            brew_mismatches.append(f"{target}:mismatch")
    if brew_mismatches:
        add_finding(
            "HOMEBREW_CHECKSUM_MISMATCH",
            "homebrew",
            "Homebrew SHA-256 parity failure: " + ", ".join(brew_mismatches),
        )
    channels["homebrew"] = {
        "status": "pass" if brew_ver == version and not brew_mismatches else "fail",
        "version": brew_ver,
        "mismatches": brew_mismatches,
    }

    # 5. Nix Flake & Cachix publication
    nix = snapshot.get("nix_cachix") or {}
    nix_ver = nix.get("cargo_version")
    cachix_ok = bool(nix.get("cachix_public"))
    nix_linux_ok = bool(nix.get("x86_64_linux_verified"))
    nix_darwin_ok = bool(nix.get("aarch64_darwin_verified"))
    nix_cachix_pushed = bool(nix.get("cachix_published"))
    nix_git_deps = bool(nix.get("has_git_dependencies"))
    if nix_git_deps:
        add_finding(
            "NIX_GIT_VENDORING_BLOCKER",
            "nix_cachix",
            "Cargo.lock contains Git dependencies that break Nix buildRustPackage without outputHashes",
        )
    if nix_ver != version or not (cachix_ok and nix_linux_ok and nix_darwin_ok and nix_cachix_pushed):
        add_finding(
            "NIX_CACHIX_UNQUALIFIED",
            "nix_cachix",
            (
                f"Nix/Cachix incomplete for {version}: cargo_version={nix_ver!r}, "
                f"linux={nix_linux_ok}, darwin={nix_darwin_ok}, cachix_published={nix_cachix_pushed}"
            ),
        )
    channels["nix_cachix"] = {
        "status": "pass"
        if not nix_git_deps
        and nix_ver == version
        and cachix_ok
        and nix_linux_ok
        and nix_darwin_ok
        and nix_cachix_pushed
        else "fail",
        "cargo_version": nix_ver,
        "x86_64_linux_verified": nix_linux_ok,
        "aarch64_darwin_verified": nix_darwin_ok,
        "cachix_published": nix_cachix_pushed,
    }

    # 6. GHCR multi-arch OCI indices (debian + alpine, amd64 + arm64)
    ghcr = snapshot.get("ghcr") or {}
    ghcr_missing: list[str] = []
    for variant in GHCR_VARIANTS:
        tag = f"v{version}-{variant}"
        arches = set(ghcr.get(tag) or [])
        if not arches:
            ghcr_missing.append(f"{tag}:missing")
            continue
        for arch in GHCR_ARCHES:
            if arch not in arches:
                ghcr_missing.append(f"{tag}:missing_{arch}")
    if ghcr_missing:
        add_finding(
            "GHCR_ARCH_INCOMPLETE",
            "ghcr",
            "GHCR multi-arch OCI indices incomplete: " + ", ".join(ghcr_missing),
        )
    channels["ghcr"] = {
        "status": "pass" if not ghcr_missing else "fail",
        "missing": ghcr_missing,
    }

    # 7. Local / CI environment stale cache, shadowed binary, & controller contract checks
    local = snapshot.get("local")
    if require_local or local is not None:
        local = local or {}
        binaries = local.get("binaries") or []
        shadowed: list[str] = []
        active_version: str | None = None
        for idx, entry in enumerate(binaries):
            bpath = str(entry.get("path") or "<unknown>")
            bver = entry.get("version")
            if idx == 0:
                active_version = bver
            if bver != version:
                shadowed.append(f"{bpath} ({bver!r} != {version!r})")
        if not binaries:
            add_finding(
                "LOCAL_BINARY_MISSING",
                "local",
                f"No decapod executable found matching expected release {version}",
            )
        if shadowed:
            add_finding(
                "STALE_SHADOWED_BINARY",
                "local",
                "Stale or shadowed decapod binaries detected: " + ", ".join(shadowed),
            )
        declared = local.get("agents_declared_release")
        if declared and active_version and declared != active_version:
            add_finding(
                "INCOMPATIBLE_CONTROLLER_CONTRACT",
                "local",
                f"AGENTS.md declares decapod {declared} but active controller reports {active_version}",
            )
        channels["local"] = {
            "status": "pass"
            if binaries and not shadowed and (not declared or declared == active_version)
            else "fail",
            "active_version": active_version,
            "agents_declared_release": declared,
            "stale_or_shadowed": shadowed,
        }

    # Explicit invariant: native GitHub Release success alone NEVER signals convergence
    native_only = (
        channels["github_releases"]["status"] == "pass"
        and any(
            channels[name]["status"] != "pass"
            for name in ("crates_io", "cargo_binstall", "homebrew", "nix_cachix", "ghcr")
        )
    )
    if native_only:
        add_finding(
            "PARTIAL_RELEASE_NOT_CONVERGED",
            "summary",
            "Native GitHub Release passed, but one or more downstream channels remain unconverged",
        )

    return {
        "schema": "decapod.release-convergence.v1",
        "target_version": version,
        "converged": len(findings) == 0,
        "native_only_partial": native_only,
        "channels": channels,
        "findings": findings,
    }


def _parse_toml_string(raw: str) -> str:
    raw = raw.strip()
    if len(raw) >= 2 and raw[0] == '"' and raw[-1] == '"':
        return json.loads(raw)
    if len(raw) >= 2 and raw[0] == "'" and raw[-1] == "'":
        return raw[1:-1]
    return raw


def _parse_cargo_toml_minimal(text: str) -> dict[str, Any]:
    if tomllib is not None:
        return tomllib.loads(text)
    section = ""
    pkg: dict[str, Any] = {}
    binstall: dict[str, Any] = {}
    for line in text.splitlines():
        stripped = line.split("#", 1)[0].strip()
        if not stripped:
            continue
        if stripped.startswith("[") and stripped.endswith("]"):
            section = stripped[1:-1].strip()
            continue
        if "=" not in stripped:
            continue
        k, v = stripped.split("=", 1)
        key = k.strip()
        val = _parse_toml_string(v)
        if section == "package" and key in ("name", "version", "repository"):
            pkg[key] = val
        elif section == "package.metadata.binstall":
            binstall[key] = val
    pkg["metadata"] = {"binstall": binstall}
    return {"package": pkg}


def _parse_cargo_lock_minimal(text: str) -> dict[str, Any]:
    if tomllib is not None:
        return tomllib.loads(text)
    packages: list[dict[str, Any]] = []
    cur: dict[str, Any] | None = None
    for line in text.splitlines():
        stripped = line.strip()
        if stripped == "[[package]]":
            if cur is not None:
                packages.append(cur)
            cur = {}
            continue
        if cur is None or not stripped or stripped.startswith("#"):
            continue
        if stripped.startswith("["):
            cur = None
            continue
        if "=" in stripped:
            k, v = stripped.split("=", 1)
            key = k.strip()
            if key in ("name", "version", "source"):
                cur[key] = _parse_toml_string(v)
    if cur is not None:
        packages.append(cur)
    return {"package": packages}


def collect_live_snapshot(version: str, repo_root: pathlib.Path, check_local: bool) -> dict[str, Any]:
    cargo_toml = _parse_cargo_toml_minimal((repo_root / "Cargo.toml").read_text(encoding="utf-8"))
    cargo_lock = _parse_cargo_lock_minimal((repo_root / "Cargo.lock").read_text(encoding="utf-8"))

    # 1. crates.io sparse index for decapod & locked direct registry deps
    code, idx_text = http_get_text(f"https://index.crates.io/{sparse_index_path('decapod')}")
    versions_list: list[dict[str, Any]] = []
    if code == 200:
        for line in idx_text.splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                versions_list.append(json.loads(line))
            except json.JSONDecodeError:
                continue
    non_yanked = [r["vers"] for r in versions_list if not r.get("yanked") and "vers" in r]
    max_ver = non_yanked[-1] if non_yanked else None

    dep_checks: list[dict[str, Any]] = []
    has_git_deps = False
    for pkg in cargo_lock.get("package") or []:
        if pkg.get("name") == "decapod":
            continue
        src = str(pkg.get("source") or "")
        if not src.startswith("registry+"):
            has_git_deps = True
            dep_checks.append({
                "name": pkg.get("name"),
                "version": pkg.get("version"),
                "git_or_path": True,
                "published": False,
            })

    # Verify critical DecapodLabs registry deps explicitly against sparse index
    for dep_name in ("memoria-core", "dactyl-db"):
        locked = next(
            (p for p in (cargo_lock.get("package") or []) if p.get("name") == dep_name),
            None,
        )
        if not locked:
            continue
        dver = str(locked.get("version") or "")
        dcode, dtext = http_get_text(f"https://index.crates.io/{sparse_index_path(dep_name)}")
        published = False
        if dcode == 200:
            for line in dtext.splitlines():
                if not line.strip():
                    continue
                try:
                    row = json.loads(line)
                    if row.get("vers") == dver and not row.get("yanked"):
                        published = True
                        break
                except json.JSONDecodeError:
                    continue
        dep_checks.append({
            "name": dep_name,
            "version": dver,
            "git_or_path": not str(locked.get("source") or "").startswith("registry+"),
            "published": published,
        })

    # 2. GitHub Releases
    gh_headers: dict[str, str] = {"Accept": "application/vnd.github+json"}
    gh_tok = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN")
    if gh_tok:
        gh_headers["Authorization"] = f"Bearer {gh_tok}"
    rcode, rtext = http_get_text(
        f"https://api.github.com/repos/DecapodLabs/decapod/releases/tags/v{version}",
        headers=gh_headers,
    )
    gh_assets: dict[str, dict[str, Any]] = {}
    gh_rel_obj: dict[str, Any] = {}
    if rcode == 200:
        gh_rel_obj = json.loads(rtext)
        for asset in gh_rel_obj.get("assets") or []:
            aname = str(asset.get("name") or "")
            raw_digest = str(asset.get("digest") or "")
            sha_hex = raw_digest.removeprefix("sha256:") if raw_digest.startswith("sha256:") else ""
            entry: dict[str, Any] = {
                "size": asset.get("size"),
                "url": asset.get("browser_download_url"),
                "sha256": sha_hex,
            }
            if aname.endswith(".tar.xz.sha256") and entry["url"]:
                sc, stext = http_get_text(entry["url"])
                if sc == 200:
                    parsed = parse_sha256_file(stext, aname.removesuffix(".sha256"))
                    if parsed:
                        entry["sha256"] = parsed
            gh_assets[aname] = entry

    # 3. Cargo Binstall metadata & URL HEAD checks
    bmeta = ((cargo_toml.get("package") or {}).get("metadata") or {}).get("binstall") or {}
    repo_url = str((cargo_toml.get("package") or {}).get("repository") or "https://github.com/DecapodLabs/decapod").rstrip("/")
    reachable_targets: dict[str, bool] = {}
    for target in TARGETS:
        url = f"{repo_url}/releases/download/v{version}/decapod-{target}.tar.xz"
        st = http_head_status(url)
        reachable_targets[target] = st in (200, 302)

    # 4. Homebrew tap Formula/decapod.rb
    bcode, btext = http_get_text(
        "https://raw.githubusercontent.com/DecapodLabs/homebrew-tap/main/Formula/decapod.rb"
    )
    brew_ver, brew_shas = parse_homebrew_formula(btext) if bcode == 200 else (None, {})

    # 5. Nix / Cachix
    ccode, ctext = http_get_text("https://app.cachix.org/api/v1/cache/decapod")
    cachix_public = False
    if ccode == 200:
        try:
            cachix_public = bool(json.loads(ctext).get("isPublic"))
        except json.JSONDecodeError:
            cachix_public = False

    nix_linux_ok = False
    nix_darwin_ok = False
    cachix_published = False
    wcode, wtext = http_get_text(
        "https://api.github.com/repos/DecapodLabs/decapod/actions/workflows/nix-flake.yml/runs?per_page=20",
        headers=gh_headers,
    )
    if wcode == 200:
        runs = json.loads(wtext).get("workflow_runs") or []
        matching_runs = [
            r for r in runs
            if r.get("conclusion") == "success"
            and (
                r.get("head_branch") == f"v{version}"
                or f"release v{version}" in str(r.get("display_title") or "")
            )
        ]
        for run in matching_runs:
            jcode, jtext = http_get_text(run["jobs_url"], headers=gh_headers)
            if jcode != 200:
                continue
            jobs = json.loads(jtext).get("jobs") or []
            by_name = {j.get("name"): j.get("conclusion") for j in jobs}
            if by_name.get("nix (ubuntu-latest)") == "success":
                nix_linux_ok = True
            if by_name.get("nix (macos-latest)") == "success":
                nix_darwin_ok = True
            if (
                by_name.get("cachix (ubuntu-latest)") == "success"
                and by_name.get("cachix (macos-latest)") == "success"
            ):
                cachix_published = True
                break

    # 6. GHCR anonymous multi-arch index verification
    tcode, ttext = http_get_text(
        "https://ghcr.io/token?service=ghcr.io&scope=repository:decapodlabs/decapod:pull"
    )
    ghcr_token = json.loads(ttext).get("token") if tcode == 200 else None
    ghcr_map: dict[str, list[str]] = {}
    if ghcr_token:
        for variant in GHCR_VARIANTS:
            tag = f"v{version}-{variant}"
            mcode, mtext = http_get_text(
                f"https://ghcr.io/v2/decapodlabs/decapod/manifests/{tag}",
                headers={
                    "Authorization": f"Bearer {ghcr_token}",
                    "Accept": "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json",
                },
            )
            if mcode == 200:
                doc = json.loads(mtext)
                plats = sorted({
                    f"{m['platform']['os']}/{m['platform']['architecture']}"
                    for m in (doc.get("manifests") or [])
                    if isinstance(m.get("platform"), dict)
                    and m["platform"].get("os")
                    and m["platform"].get("architecture")
                    and m["platform"].get("os") != "unknown"
                })
                ghcr_map[tag] = plats

    snapshot: dict[str, Any] = {
        "crates_io": {
            "max_version": max_ver,
            "versions": versions_list,
            "dependencies": dep_checks,
        },
        "github_releases": {
            "tag_name": gh_rel_obj.get("tag_name"),
            "draft": bool(gh_rel_obj.get("draft")),
            "prerelease": bool(gh_rel_obj.get("prerelease")),
            "assets": gh_assets,
        },
        "cargo_binstall": {
            "pkg_url": bmeta.get("pkg-url"),
            "bin_dir": bmeta.get("bin-dir"),
            "pkg_fmt": bmeta.get("pkg-fmt"),
            "reachable_targets": reachable_targets,
        },
        "homebrew": {
            "version": brew_ver,
            "sha256_by_target": brew_shas,
        },
        "nix_cachix": {
            "cargo_version": (cargo_toml.get("package") or {}).get("version"),
            "has_git_dependencies": has_git_deps,
            "cachix_public": cachix_public,
            "x86_64_linux_verified": nix_linux_ok,
            "aarch64_darwin_verified": nix_darwin_ok,
            "cachix_published": cachix_published,
        },
        "ghcr": ghcr_map,
    }

    if check_local:
        candidates: list[pathlib.Path] = []
        seen_paths: set[str] = set()
        for directory in os.environ.get("PATH", "").split(os.pathsep):
            if not directory:
                continue
            cand = pathlib.Path(directory) / "decapod"
            if cand.is_file() and os.access(cand, os.X_OK):
                key = str(cand)
                if key not in seen_paths:
                    seen_paths.add(key)
                    candidates.append(cand)
        for extra in (
            pathlib.Path("/opt/homebrew/bin/decapod"),
            pathlib.Path.home() / ".cargo/bin/decapod",
        ):
            if extra.is_file() and os.access(extra, os.X_OK) and str(extra) not in seen_paths:
                seen_paths.add(str(extra))
                candidates.append(extra)

        binaries: list[dict[str, Any]] = []
        for cand in candidates:
            ver_out = None
            try:
                res = subprocess.run(
                    [str(cand), "system", "version"],
                    capture_output=True,
                    text=True,
                    timeout=10,
                    check=False,
                )
                m = DECAPOD_VERSION_RE.search(res.stdout + "\n" + res.stderr)
                if m:
                    ver_out = m.group(1)
            except Exception:  # noqa: BLE001
                ver_out = None
            binaries.append({"path": str(cand), "version": ver_out})

        declared_release = None
        agents_md = repo_root / "AGENTS.md"
        if agents_md.is_file():
            m = AGENTS_RELEASE_RE.search(agents_md.read_text(encoding="utf-8", errors="replace"))
            if m:
                declared_release = m.group(1)

        snapshot["local"] = {
            "binaries": binaries,
            "agents_declared_release": declared_release,
        }

    return snapshot


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Verify Decapod multi-channel release convergence and local/CI controller contracts (#2675)."
    )
    parser.add_argument("--version", required=True, help="Expected Decapod release semver (e.g. 0.200.1)")
    parser.add_argument("--repo-root", default=".", help="Path to repository checkout")
    parser.add_argument("--fixture-json", help="Offline fixture JSON path for deterministic policy tests")
    parser.add_argument("--check-local", action="store_true", help="Also verify local PATH binaries and AGENTS.md contract")
    args = parser.parse_args()

    if args.fixture_json:
        snapshot = json.loads(pathlib.Path(args.fixture_json).read_text(encoding="utf-8"))
    else:
        snapshot = collect_live_snapshot(args.version, pathlib.Path(args.repo_root).resolve(), args.check_local)

    report = evaluate_convergence(args.version, snapshot, require_local=args.check_local)
    print(json.dumps(report, indent=2, sort_keys=True))
    return 0 if report["converged"] else 1


if __name__ == "__main__":
    sys.exit(main())
