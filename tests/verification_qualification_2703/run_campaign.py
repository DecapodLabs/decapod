#!/usr/bin/env python3
"""Independently replayable verification mutation campaign harness (#2703/#2704).

Adapts the frozen-fixture mutation methodology:
- Never mutates the active repository checkout or publishes mutated binaries.
- Copies the repository into an isolated disposable temp directory with an
  isolated disposable CARGO_TARGET_DIR.
- Runs unmodified clean baseline checks BEFORE and AFTER the mutation batch.
- Classifies every case strictly with the 7-state taxonomy:
  killed | survived | invalid | equivalent | timeout | not_run | indeterminate
- Never counts invalid/timeout/not_run/indeterminate cases as successes, and
  reports explicit denominator: detected / executed_valid_determinate_non_equivalent.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

TAXONOMY = {
    "killed",
    "survived",
    "invalid",
    "equivalent",
    "timeout",
    "not_run",
    "indeterminate",
}

EXCLUDED_TOP_LEVEL = {
    ".git",
    ".decapod",
    "target",
    "dist",
    "node_modules",
    ".venv",
}

TEST_RESULT_RE = re.compile(
    r"test result:\s+(ok|FAILED)\.\s+(\d+)\s+passed;\s+(\d+)\s+failed;\s+(\d+)\s+ignored"
)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def run_cmd(
    args: list[str],
    cwd: Path,
    env: dict[str, str] | None = None,
    timeout_secs: int = 300,
) -> dict[str, Any]:
    t0 = time.monotonic()
    try:
        proc = subprocess.run(
            args,
            cwd=str(cwd),
            env=env,
            capture_output=True,
            text=True,
            timeout=timeout_secs,
        )
        elapsed_ms = int((time.monotonic() - t0) * 1000)
        return {
            "timed_out": False,
            "returncode": proc.returncode,
            "stdout": proc.stdout,
            "stderr": proc.stderr,
            "elapsed_ms": elapsed_ms,
        }
    except subprocess.TimeoutExpired as exc:
        elapsed_ms = int((time.monotonic() - t0) * 1000)
        return {
            "timed_out": True,
            "returncode": None,
            "stdout": (exc.stdout or "") if isinstance(exc.stdout, str) else "",
            "stderr": (exc.stderr or "") if isinstance(exc.stderr, str) else "",
            "elapsed_ms": elapsed_ms,
        }


def parse_test_counts(stdout: str) -> tuple[int, int, int, int]:
    passed = 0
    failed = 0
    ignored = 0
    blocks = 0
    for m in TEST_RESULT_RE.finditer(stdout):
        blocks += 1
        passed += int(m.group(2))
        failed += int(m.group(3))
        ignored += int(m.group(4))
    return passed, failed, ignored, blocks


def classify_cargo_run(
    run: dict[str, Any], case_kind: str
) -> tuple[str, str, dict[str, int]]:
    if run["timed_out"]:
        return "timeout", "execution_timeout", {"passed": 0, "failed": 0, "ignored": 0, "blocks": 0}

    stdout = run["stdout"]
    stderr = run["stderr"]
    rc = run["returncode"]
    passed, failed, ignored, blocks = parse_test_counts(stdout)
    counts = {"passed": passed, "failed": failed, "ignored": ignored, "blocks": blocks}

    compile_error = (
        "could not compile" in stderr
        or "error[E" in stderr
        or "error: failed to run custom build command" in stderr
    )
    if compile_error:
        return "invalid", "compile_error", counts

    if blocks == 0 or (passed + failed) == 0:
        return "invalid", "zero_tests_executed", counts

    if rc != 0 and failed > 0:
        return "killed", "unit_or_integration_test", counts

    if rc == 0 and failed == 0 and passed > 0:
        if case_kind == "known_good_irrelevant_change":
            return "equivalent", "none", counts
        return "survived", "none", counts

    return "indeterminate", "ambiguous_runner_exit", counts


def copy_repo_isolated(src_root: Path, dst_root: Path) -> None:
    for entry in src_root.iterdir():
        if entry.name in EXCLUDED_TOP_LEVEL:
            continue
        dst = dst_root / entry.name
        if entry.is_dir():
            shutil.copytree(entry, dst, symlinks=True)
        else:
            shutil.copy2(entry, dst)


def capture_provenance(repo_root: Path, contracts_path: Path, seed: int) -> dict[str, Any]:
    git_sha = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=str(repo_root), text=True
    ).strip()
    git_branch = subprocess.check_output(
        ["git", "rev-parse", "--abbrev-ref", "HEAD"], cwd=str(repo_root), text=True
    ).strip()
    git_dirty = bool(
        subprocess.check_output(
            ["git", "status", "--porcelain"], cwd=str(repo_root), text=True
        ).strip()
    )
    rustc_v = subprocess.check_output(["rustc", "--version"], text=True).strip()
    cargo_v = subprocess.check_output(["cargo", "--version"], text=True).strip()
    bin_path = repo_root / "target" / "debug" / "decapod"
    bin_sha = sha256_file(bin_path) if bin_path.is_file() else None
    return {
        "captured_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "commit_sha": git_sha,
        "branch": git_branch,
        "working_tree_dirty_at_run": git_dirty,
        "candidate_binary_relpath": "target/debug/decapod",
        "candidate_binary_sha256": bin_sha,
        "rustc_version": rustc_v,
        "cargo_version": cargo_v,
        "contracts_file": str(contracts_path.relative_to(repo_root)),
        "contracts_sha256": sha256_file(contracts_path),
        "seed": seed,
        "os": platform.platform(),
        "machine": platform.machine(),
        "python_version": platform.python_version(),
    }


def apply_edits(iso_repo: Path, case: dict[str, Any]) -> list[tuple[Path, str]]:
    edits = [
        {
            "file": case["source_file"],
            "target_snippet": case["target_snippet"],
            "replacement_snippet": case["replacement_snippet"],
        }
    ]
    for extra in case.get("secondary_edits", []):
        edits.append(extra)

    backups: list[tuple[Path, str]] = []
    for edit in edits:
        p = iso_repo / edit["file"]
        orig = p.read_text(encoding="utf-8")
        target = edit["target_snippet"]
        repl = edit["replacement_snippet"]
        if target not in orig:
            raise ValueError(f"target_snippet not found in {edit['file']}")
        mutated = orig.replace(target, repl, 1)
        if mutated == orig:
            raise ValueError(f"no-op mutation in {edit['file']}")
        backups.append((p, orig))
        p.write_text(mutated, encoding="utf-8")
    return backups


def restore_edits(backups: list[tuple[Path, str]]) -> None:
    for p, orig in reversed(backups):
        p.write_text(orig, encoding="utf-8")


def run_clean_baseline(
    iso_repo: Path,
    cases: list[dict[str, Any]],
    cargo_env: dict[str, str],
    timeout_secs: int,
    label: str,
) -> dict[str, Any]:
    seen_cmds: list[list[str]] = []
    for c in cases:
        if c["cargo_args"] not in seen_cmds:
            seen_cmds.append(c["cargo_args"])

    results = []
    all_passed = True
    for args in seen_cmds:
        run = run_cmd(["cargo"] + args, iso_repo, env=cargo_env, timeout_secs=timeout_secs)
        passed, failed, ignored, blocks = parse_test_counts(run["stdout"])
        ok = (not run["timed_out"]) and run["returncode"] == 0 and blocks > 0 and passed > 0 and failed == 0
        if not ok:
            all_passed = False
        print(
            f"  [{label}] ok={ok} passed={passed} failed={failed} ms={run['elapsed_ms']} cmd={' '.join(args)}",
            flush=True,
        )
        results.append(
            {
                "command": "cargo " + " ".join(args),
                "ok": ok,
                "returncode": run["returncode"],
                "passed": passed,
                "failed": failed,
                "ignored": ignored,
                "elapsed_ms": run["elapsed_ms"],
                "evidence_sha256": sha256_bytes((run["stdout"] + "\n" + run["stderr"]).encode("utf-8")),
            }
        )
    return {
        "phase": label,
        "all_passed": all_passed,
        "command_count": len(results),
        "commands": results,
    }


def seed_isolated_target_dir(repo_root: Path, iso_target: Path) -> bool:
    """Copy-on-write seed isolated CARGO_TARGET_DIR from local target/ when available.

    Never mutates repo_root/target; all mutated builds occur strictly inside the
    disposable iso_target which is deleted on exit. Falls back to clean build.
    """
    src_target = repo_root / "target"
    if not src_target.is_dir():
        return False
    if platform.system() == "Darwin":
        res = subprocess.run(
            ["cp", "-cR", str(src_target) + "/.", str(iso_target)],
            capture_output=True,
            text=True,
        )
        if res.returncode == 0:
            return True
    return False


def execute_cases(
    repo_root: Path,
    contracts: dict[str, Any],
    selected_cases: list[dict[str, Any]],
    repeats: int,
    timeout_secs: int,
) -> dict[str, Any]:
    with tempfile.TemporaryDirectory(prefix="decapod-qual-2703-") as tmpdir:
        tmp = Path(tmpdir)
        iso_repo = tmp / "repo"
        iso_target = tmp / "target"
        iso_repo.mkdir()
        iso_target.mkdir()
        copy_repo_isolated(repo_root, iso_repo)
        seed_isolated_target_dir(repo_root, iso_target)

        cargo_env = os.environ.copy()
        cargo_env["CARGO_TARGET_DIR"] = str(iso_target)
        # Disable sccache wrapper inside isolated mutation copies so Cargo incremental
        # compilation works natively while reusing CoW-seeded external dependencies.
        cargo_env["RUSTC_WRAPPER"] = ""
        cargo_env["CARGO_BUILD_RUSTC_WRAPPER"] = ""
        cargo_env["CARGO_INCREMENTAL"] = "1"

        pre_baseline = run_clean_baseline(
            iso_repo, selected_cases, cargo_env, timeout_secs, "pre_batch_clean_baseline"
        )

        # Capture isolated compiled decapod binary digest if present after baseline.
        iso_bin = iso_target / "debug" / "decapod"
        iso_bin_sha = sha256_file(iso_bin) if iso_bin.is_file() else None

        case_results: list[dict[str, Any]] = []
        for case in selected_cases:
            if not pre_baseline["all_passed"]:
                case_results.append(
                    {
                        "id": case["id"],
                        "risk_rank": case["risk_rank"],
                        "split": case["split"],
                        "case_kind": case["case_kind"],
                        "source_file": case["source_file"],
                        "symbol": case["symbol"],
                        "expected_verdict": case["expected_verdict"],
                        "observed_verdict": "not_run",
                        "rejecting_stage": "pre_baseline_failed",
                        "repeat_consistent": False,
                        "repeat_verdicts": [],
                        "elapsed_ms": 0,
                        "counts": {"passed": 0, "failed": 0, "ignored": 0, "blocks": 0},
                        "evidence_sha256": None,
                        "matches_expectation": False,
                    }
                )
                continue

            backups: list[tuple[Path, str]] = []
            try:
                backups = apply_edits(iso_repo, case)
                repeat_verdicts: list[str] = []
                repeat_stages: list[str] = []
                total_elapsed_ms = 0
                last_counts = {"passed": 0, "failed": 0, "ignored": 0, "blocks": 0}
                evidence_blobs: list[str] = []

                for _ in range(max(1, repeats)):
                    run = run_cmd(
                        ["cargo"] + case["cargo_args"],
                        iso_repo,
                        env=cargo_env,
                        timeout_secs=timeout_secs,
                    )
                    verdict, stage, counts = classify_cargo_run(run, case["case_kind"])
                    assert verdict in TAXONOMY
                    repeat_verdicts.append(verdict)
                    repeat_stages.append(stage)
                    total_elapsed_ms += run["elapsed_ms"]
                    last_counts = counts
                    evidence_blobs.append(run["stdout"] + "\n---STDERR---\n" + run["stderr"])

                repeat_consistent = len(set(repeat_verdicts)) == 1
                final_verdict = repeat_verdicts[0] if repeat_consistent else "indeterminate"
                final_stage = repeat_stages[0] if repeat_consistent else "repeat_inconsistency"
                ev_digest = sha256_bytes("\n===REPEAT===\n".join(evidence_blobs).encode("utf-8"))
            except ValueError as exc:
                final_verdict = "invalid"
                final_stage = f"patch_error:{exc}"
                repeat_consistent = True
                repeat_verdicts = ["invalid"]
                total_elapsed_ms = 0
                last_counts = {"passed": 0, "failed": 0, "ignored": 0, "blocks": 0}
                ev_digest = sha256_bytes(str(exc).encode("utf-8"))
            finally:
                restore_edits(backups)

            case_results.append(
                {
                    "id": case["id"],
                    "risk_rank": case["risk_rank"],
                    "split": case["split"],
                    "case_kind": case["case_kind"],
                    "contract_domain": case["contract_domain"],
                    "reconciles": case.get("reconciles", []),
                    "source_file": case["source_file"],
                    "symbol": case["symbol"],
                    "command": "cargo " + " ".join(case["cargo_args"]),
                    "expected_verdict": case["expected_verdict"],
                    "observed_verdict": final_verdict,
                    "rejecting_stage": final_stage,
                    "repeat_count": max(1, repeats),
                    "repeat_verdicts": repeat_verdicts,
                    "repeat_consistent": repeat_consistent,
                    "elapsed_ms": total_elapsed_ms,
                    "counts": last_counts,
                    "evidence_sha256": ev_digest,
                    "matches_expectation": final_verdict == case["expected_verdict"],
                }
            )
            print(
                f"  [case] {case['id']} split={case['split']} expected={case['expected_verdict']} "
                f"observed={final_verdict} stage={final_stage} repeats={repeat_verdicts} ms={total_elapsed_ms}",
                flush=True,
            )

        post_baseline = run_clean_baseline(
            iso_repo, selected_cases, cargo_env, timeout_secs, "post_batch_clean_baseline"
        )

    # Summarize strictly separating bad-impl contracts from verifier-quality and known-good controls.
    bad_impl = [r for r in case_results if r["case_kind"] == "synthetic_bad_implementation"]
    verifier_ctrl = [r for r in case_results if r["case_kind"] == "verifier_quality_control"]
    good_ctrl = [r for r in case_results if r["case_kind"] == "known_good_irrelevant_change"]

    def count_verdicts(rows: list[dict[str, Any]]) -> dict[str, int]:
        out = {k: 0 for k in sorted(TAXONOMY)}
        for r in rows:
            out[r["observed_verdict"]] += 1
        return out

    bad_counts = count_verdicts(bad_impl)
    valid_denom = bad_counts["killed"] + bad_counts["survived"]
    detected = bad_counts["killed"]
    detection_rate = (detected / valid_denom) if valid_denom > 0 else None

    return {
        "isolated_baseline_binary_sha256": iso_bin_sha,
        "pre_batch_clean_baseline": pre_baseline,
        "post_batch_clean_baseline": post_baseline,
        "summary": {
            "total_cases": len(case_results),
            "bad_implementation_contracts": {
                "total": len(bad_impl),
                "taxonomy_counts": bad_counts,
                "detected_killed": detected,
                "executed_valid_determinate_non_equivalent": valid_denom,
                "detection_ratio": f"{detected}/{valid_denom}",
                "detection_rate": detection_rate,
                "excluded_non_determinate_or_invalid": (
                    bad_counts["invalid"]
                    + bad_counts["timeout"]
                    + bad_counts["not_run"]
                    + bad_counts["indeterminate"]
                    + bad_counts["equivalent"]
                ),
            },
            "verifier_quality_controls": {
                "total": len(verifier_ctrl),
                "taxonomy_counts": count_verdicts(verifier_ctrl),
                "weak_verifiers_surfaced_as_survived": sum(
                    1 for r in verifier_ctrl if r["observed_verdict"] == "survived"
                ),
            },
            "known_good_controls": {
                "total": len(good_ctrl),
                "taxonomy_counts": count_verdicts(good_ctrl),
                "clean_passes": sum(
                    1 for r in good_ctrl if r["observed_verdict"] == "equivalent"
                ),
                "false_kills": sum(
                    1 for r in good_ctrl if r["observed_verdict"] == "killed"
                ),
            },
            "all_expectations_matched": all(r["matches_expectation"] for r in case_results),
            "clean_baselines_requalified": pre_baseline["all_passed"] and post_baseline["all_passed"],
        },
        "cases": case_results,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Run #2703 verification mutation campaign")
    parser.add_argument(
        "--contracts",
        default="tests/verification_qualification_2703/contracts.v1.json",
        help="Path to frozen contracts JSON",
    )
    parser.add_argument(
        "--output",
        default="docs/conformance/empirical-assurance-2704.v1.json",
        help="Output JSON receipt path (merges mutation_campaign section if file exists)",
    )
    parser.add_argument(
        "--split",
        choices=["all", "train_calibration", "frozen_holdout"],
        default="all",
        help="Contract split to execute",
    )
    parser.add_argument("--repeats", type=int, default=2, help="Repeat runs per case")
    parser.add_argument("--timeout", type=int, default=600, help="Per-command timeout seconds")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parents[2]
    contracts_path = (repo_root / args.contracts).resolve()
    contracts = json.loads(contracts_path.read_text(encoding="utf-8"))

    selected = contracts["cases"]
    if args.split != "all":
        selected = [c for c in selected if c["split"] == args.split]

    provenance = capture_provenance(repo_root, contracts_path, contracts["seed"])
    execution = execute_cases(repo_root, contracts, selected, args.repeats, args.timeout)

    out_path = (repo_root / args.output).resolve()
    out_path.parent.mkdir(parents=True, exist_ok=True)
    if out_path.is_file():
        existing = json.loads(out_path.read_text(encoding="utf-8"))
    else:
        existing = {
            "schema_version": "decapod.empirical-assurance-report.v1",
            "issue_refs": ["#2703", "#2704"],
        }

    existing["provenance"] = provenance
    existing["mutation_campaign"] = {
        "split_executed": args.split,
        "repeats_per_case": args.repeats,
        "contracts_schema_version": contracts["schema_version"],
        "reconciled_existing_suites": contracts["reconciled_existing_suites"],
        **execution,
    }
    out_path.write_text(json.dumps(existing, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    s = execution["summary"]
    bad = s["bad_implementation_contracts"]
    print(
        f"[run_campaign] split={args.split} bad_impl={bad['detection_ratio']} "
        f"verifier_ctrl_caught={s['verifier_quality_controls']['weak_verifiers_surfaced_as_survived']}/{s['verifier_quality_controls']['total']} "
        f"known_good_false_kills={s['known_good_controls']['false_kills']} "
        f"baselines_ok={s['clean_baselines_requalified']} "
        f"all_expected={s['all_expectations_matched']}"
    )
    return 0 if (s["all_expectations_matched"] and s["clean_baselines_requalified"]) else 1


if __name__ == "__main__":
    sys.exit(main())
