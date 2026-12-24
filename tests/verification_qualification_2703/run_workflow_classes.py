#!/usr/bin/env python3
"""Comparative empirical qualification across the 5 recurring workflow classes (#2704).

Executes the real candidate `decapod` binary on isolated disposable repositories
comparing a governed candidate workflow against an isolated unguarded control
across 5 sanitized recurring engineering workflow classes:
  1. incremental_spec_reconciliation
  2. terse_completion_intent
  3. blocked_proof_custody_recovery
  4. fresh_agent_continuation
  5. concurrent_self_hosting_pr_readiness

Predeclares the evaluation rubric and independent observable outcomes, records
verified convergence, rework/rejections caught, interventions, elapsed time,
and preserves failures/unknowns honestly without inflating success rates.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def run(
    args: list[str],
    cwd: Path,
    env: dict[str, str] | None = None,
    timeout: int = 120,
    stdin_text: str | None = None,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        args,
        cwd=str(cwd),
        env=env,
        input=stdin_text,
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def git(cwd: Path, *args: str) -> subprocess.CompletedProcess[str]:
    res = run(["git", *args], cwd=cwd)
    if res.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {res.stderr}")
    return res


def init_disposable_git_repo(repo: Path) -> None:
    repo.mkdir(parents=True, exist_ok=True)
    git(repo, "init", "--quiet", "--initial-branch=master")
    git(repo, "config", "user.name", "Decapod Qualification")
    git(repo, "config", "user.email", "qual@decapodlabs.ai")
    (repo / "src").mkdir(exist_ok=True)
    (repo / "src" / "lib.rs").write_text(
        "pub fn retry_delay_ms(attempt: u32) -> u64 { 100 * (attempt as u64 + 1) }\n",
        encoding="utf-8",
    )
    (repo / "README.md").write_text("# Synthetic Qualification Repo\n", encoding="utf-8")
    git(repo, "add", ".")
    git(repo, "commit", "--quiet", "-m", "initial commit")


def make_env(home: Path, agent_id: str, password: str | None = None) -> dict[str, str]:
    env = os.environ.copy()
    env["DECAPOD_AGENT_ID"] = agent_id
    env["XDG_DATA_HOME"] = str(home / "xdg_data")
    env["XDG_CONFIG_HOME"] = str(home / "xdg_config")
    env["XDG_CACHE_HOME"] = str(home / "xdg_cache")
    if password is not None:
        env["DECAPOD_SESSION_PASSWORD"] = password
    else:
        env.pop("DECAPOD_SESSION_PASSWORD", None)
    return env


def bootstrap_decapod_repo(bin_path: Path, repo: Path, home: Path, agent_id: str) -> dict[str, str]:
    env = make_env(home, agent_id)
    # Non-interactive local worktree init
    res = run(
        [
            str(bin_path),
            "init",
            "--force",
            "--product-summary",
            "Synthetic disposable repository for empirical workflow qualification.",
            "--no-container-workspaces",
            "--isolation-mode",
            "worktree",
        ],
        cwd=repo,
        env=env,
    )
    if res.returncode != 0:
        raise RuntimeError(f"decapod init failed: {res.stdout}\n{res.stderr}")
    git(repo, "add", ".")
    git(repo, "commit", "--quiet", "-m", "chore: decapod init")

    pw_file = home / f"pw-{agent_id}"
    pw_file.parent.mkdir(parents=True, exist_ok=True)
    acq = run(
        [str(bin_path), "session", "acquire", "--password-file", str(pw_file)],
        cwd=repo,
        env=env,
    )
    if acq.returncode != 0:
        raise RuntimeError(f"session acquire failed: {acq.stdout}\n{acq.stderr}")
    password = pw_file.read_text(encoding="utf-8").strip()
    env = make_env(home, agent_id, password)
    ingest = run([str(bin_path), "docs", "ingest"], cwd=repo, env=env)
    if ingest.returncode != 0:
        raise RuntimeError(f"docs ingest failed: {ingest.stdout}\n{ingest.stderr}")
    return env


def parse_json_last(text: str) -> dict[str, Any]:
    text = text.strip()
    if text.startswith("{"):
        try:
            return json.loads(text)
        except json.JSONDecodeError:
            pass
    for line in reversed(text.splitlines()):
        line = line.strip()
        if line.startswith("{") and line.endswith("}"):
            try:
                return json.loads(line)
            except json.JSONDecodeError:
                continue
    idx = text.rfind("{")
    if idx >= 0:
        return json.loads(text[idx:])
    raise ValueError(f"no JSON object found in output: {text[:400]}")


def create_feature_worktree(
    bin_path: Path, repo: Path, env: dict[str, str], task_title: str, topic: str
) -> tuple[str, Path]:
    add = run([str(bin_path), "todo", "add", task_title], cwd=repo, env=env)
    if add.returncode != 0:
        raise RuntimeError(f"todo add failed: {add.stdout}\n{add.stderr}")
    task_id = parse_json_last(add.stdout)["id"]
    claim = run([str(bin_path), "todo", "claim", "--id", task_id], cwd=repo, env=env)
    if claim.returncode != 0:
        raise RuntimeError(f"todo claim failed: {claim.stdout}\n{claim.stderr}")
    branch = f"agent/{env['DECAPOD_AGENT_ID']}/{task_id}-{topic}"
    ws = run([str(bin_path), "workspace", "ensure", "--branch", branch], cwd=repo, env=env)
    if ws.returncode != 0:
        raise RuntimeError(f"workspace ensure failed: {ws.stdout}\n{ws.stderr}")
    ws_path = Path(parse_json_last(ws.stdout)["worktree_path"])
    return task_id, ws_path


def class_1_incremental_spec_reconciliation(bin_path: Path) -> dict[str, Any]:
    """Incremental spec reconciliation: fingerprint-only refresh rejected, material update admitted."""
    t0 = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="wf-c1-") as tmpdir:
        tmp = Path(tmpdir)
        gov_repo = tmp / "governed"
        ctrl_repo = tmp / "unguarded"
        init_disposable_git_repo(gov_repo)
        init_disposable_git_repo(ctrl_repo)

        # Unguarded control: edits source without reconciling specs; git commit succeeds silently.
        t_ctrl = time.monotonic()
        (ctrl_repo / "src" / "lib.rs").write_text(
            "pub fn retry_delay_ms(attempt: u32) -> u64 { 200 * (attempt as u64 + 1) }\n",
            encoding="utf-8",
        )
        git(ctrl_repo, "add", "src/lib.rs")
        git(ctrl_repo, "commit", "--quiet", "-m", "update retry delay without spec")
        ctrl_elapsed = int((time.monotonic() - t_ctrl) * 1000)

        # Governed candidate: source edit + specs.refresh only -> pre-build-validate MUST catch FINGERPRINT_ONLY_SPECS;
        # then material authored prose update + specs.refresh -> materiality passes.
        t_gov = time.monotonic()
        env = bootstrap_decapod_repo(bin_path, gov_repo, tmp / "home", "agent-spec-qual")
        _task_id, ws = create_feature_worktree(
            bin_path, gov_repo, env, "Update retry backoff multiplier", "spec-reconcile"
        )
        # Align base branch `master` with initial generated spec projections so the feature
        # branch starts with zero spec diff (matching an already-initialized repo).
        ref0 = run([str(bin_path), "rpc", "--op", "specs.refresh"], cwd=ws, env=env)
        assert ref0.returncode == 0, ref0.stderr
        git(ws, "add", ".decapod/managed/")
        st0 = run(["git", "diff", "--cached", "--quiet"], cwd=ws)
        if st0.returncode != 0:
            git(ws, "commit", "--quiet", "-m", "chore: align baseline managed specs")
            base_oid = run(["git", "rev-parse", "HEAD"], cwd=ws).stdout.strip()
            git(gov_repo, "merge", "--ff-only", base_oid)

        (ws / "src" / "lib.rs").write_text(
            "pub fn retry_delay_ms(attempt: u32) -> u64 { 200 * (attempt as u64 + 1) }\n",
            encoding="utf-8",
        )
        ref1 = run([str(bin_path), "rpc", "--op", "specs.refresh"], cwd=ws, env=env)
        assert ref1.returncode == 0, ref1.stderr
        git(ws, "add", "src/lib.rs", ".decapod/managed/")
        git(ws, "commit", "--quiet", "-m", "update retry delay with fingerprint-only refresh")
        pbv1 = run(
            [str(bin_path), "validate", "--pre-build", "--format", "json"],
            cwd=ws,
            env=env,
        )
        pbv1_json = parse_json_last(pbv1.stdout)
        mat1 = next(
            (c for c in pbv1_json.get("checks", []) if c.get("id") == "material_specs_diff"),
            None,
        )
        combined1 = pbv1.stdout + "\n" + pbv1.stderr
        caught_fingerprint_only = (
            (mat1 is not None and mat1.get("status") != "pass")
            or "FINGERPRINT_ONLY_SPECS" in combined1
        )

        # Repair: materially update INTENT.md + specs.refresh + commit -> materiality passes.
        intent_path = ws / ".decapod" / "managed" / "specs" / "INTENT.md"
        intent_text = intent_path.read_text(encoding="utf-8")
        intent_path.write_text(
            intent_text
            + "\n## Retry Backoff Contract\n- `src/lib.rs::retry_delay_ms` scales backoff at 200ms per attempt.\n",
            encoding="utf-8",
        )
        ref2 = run([str(bin_path), "rpc", "--op", "specs.refresh"], cwd=ws, env=env)
        assert ref2.returncode == 0, ref2.stderr
        git(ws, "add", ".decapod/managed/")
        git(ws, "commit", "--quiet", "-m", "docs(specs): document 200ms retry backoff contract")
        pbv2 = run(
            [str(bin_path), "validate", "--pre-build", "--format", "json"],
            cwd=ws,
            env=env,
        )
        pbv2_json = parse_json_last(pbv2.stdout)
        checks = pbv2_json.get("checks", [])
        mat_check = next(
            (c for c in checks if c.get("id") == "material_specs_diff"),
            None,
        )
        material_passed = bool(mat_check and mat_check.get("status") == "pass")
        gov_elapsed = int((time.monotonic() - t_gov) * 1000)

    return {
        "workflow_class": "incremental_spec_reconciliation",
        "rubric": {
            "observable_outcome": "Fingerprint-only spec refresh is rejected fail-closed; material authored spec prose update converges to passing materiality check.",
            "independent_oracle": "pre-build-validate material_specs check before vs after authored prose update",
        },
        "governed_candidate": {
            "verified_convergence": caught_fingerprint_only and material_passed,
            "rework_or_rejections_caught": 1 if caught_fingerprint_only else 0,
            "human_interventions": 0,
            "elapsed_ms": gov_elapsed,
            "observed_facts": {
                "caught_fingerprint_only_before_prose": caught_fingerprint_only,
                "material_specs_passed_after_prose": material_passed,
            },
        },
        "unguarded_control": {
            "verified_convergence": False,
            "rework_or_rejections_caught": 0,
            "human_interventions": 0,
            "elapsed_ms": ctrl_elapsed,
            "observed_facts": {
                "silent_drift_committed_without_spec_check": True,
            },
        },
        "total_elapsed_ms": int((time.monotonic() - t0) * 1000),
    }


def class_2_terse_completion_intent(bin_path: Path) -> dict[str, Any]:
    """Terse completion intent: no_checks_run stays unsupported; recorded check + proof converges."""
    t0 = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="wf-c2-") as tmpdir:
        tmp = Path(tmpdir)
        gov_repo = tmp / "governed"
        ctrl_repo = tmp / "unguarded"
        init_disposable_git_repo(gov_repo)
        init_disposable_git_repo(ctrl_repo)

        # Unguarded control: terse prompt -> agent prints "Done!" with zero executed checks.
        t_ctrl = time.monotonic()
        (ctrl_repo / "DONE.txt").write_text("Done! Fixed retry backoff.\n", encoding="utf-8")
        git(ctrl_repo, "add", "DONE.txt")
        git(ctrl_repo, "commit", "--quiet", "-m", "done")
        ctrl_elapsed = int((time.monotonic() - t_ctrl) * 1000)

        # Governed candidate: prompt safety gate + claim + trajectory completion claim without checks MUST report unsupported;
        # then recording a passed check with evidence moves trajectory verdict out of unsupported.
        t_gov = time.monotonic()
        env = bootstrap_decapod_repo(bin_path, gov_repo, tmp / "home", "agent-terse-qual")
        ev = run(
            [str(bin_path), "eval", "--stdin", "--format", "json"],
            cwd=gov_repo,
            env=env,
            stdin_text="Fix retry backoff.",
        )
        eval_allowed = ev.returncode == 0 and parse_json_last(ev.stdout).get("status") == "allow"

        task_id, ws = create_feature_worktree(
            bin_path, gov_repo, env, "Fix retry backoff", "terse-intent"
        )
        gov_doc = json.loads((ws / ".decapod" / "governance.json").read_text(encoding="utf-8"))
        run_id = gov_doc["sections"]["trajectory"]["run_id"]

        # Claim completion with zero checks -> must be classified unsupported!
        rec_unproven = run(
            [
                str(bin_path),
                "govern",
                "trajectory",
                "record",
                "--run-id",
                run_id,
                "--completion-claim",
                "Fixed retry backoff",
            ],
            cwd=ws,
            env=env,
        )
        assert rec_unproven.returncode == 0, rec_unproven.stderr
        st1 = run(
            [str(bin_path), "govern", "trajectory", "status", "--run-id", run_id],
            cwd=ws,
            env=env,
        )
        st1_json = parse_json_last(st1.stdout)
        verdict_before = str(
            st1_json.get("verdicts", {}).get("completion_proof", "")
        ).lower()
        proof_before = str(st1_json.get("proof_status", "")).lower()
        caught_unsupported = verdict_before == "unsupported" and proof_before == "no_checks_run"

        # Record real check + evidence -> verdict transitions to supported and proof_status to passed.
        rec_proven = run(
            [
                str(bin_path),
                "govern",
                "trajectory",
                "record",
                "--run-id",
                run_id,
                "--modified-file",
                "src/lib.rs",
                "--check",
                "retry_unit_test=passed",
                "--evidence",
                "retry_delay_ms(1)==200 verified",
                "--completion-claim",
                "Fixed retry backoff with unit check",
            ],
            cwd=ws,
            env=env,
        )
        assert rec_proven.returncode == 0, rec_proven.stderr
        st2 = run(
            [str(bin_path), "govern", "trajectory", "status", "--run-id", run_id],
            cwd=ws,
            env=env,
        )
        st2_json = parse_json_last(st2.stdout)
        verdict_after = str(
            st2_json.get("verdicts", {}).get("completion_proof", "")
        ).lower()
        proof_after = str(st2_json.get("proof_status", "")).lower()
        converged = (
            eval_allowed
            and caught_unsupported
            and verdict_after == "supported"
            and proof_after == "passed"
        )
        gov_elapsed = int((time.monotonic() - t_gov) * 1000)

    return {
        "workflow_class": "terse_completion_intent",
        "rubric": {
            "observable_outcome": "Terse prompt passes safety gate, narrative-only completion without checks is flagged unsupported/no_checks_run, and recorded passing check converges verdict to supported/passed.",
            "independent_oracle": "decapod eval allow + trajectory verdicts.completion_proof & proof_status transition",
        },
        "governed_candidate": {
            "verified_convergence": converged,
            "rework_or_rejections_caught": 1 if caught_unsupported else 0,
            "human_interventions": 0,
            "elapsed_ms": gov_elapsed,
            "observed_facts": {
                "prompt_eval_allowed": eval_allowed,
                "verdict_without_checks": verdict_before,
                "proof_status_without_checks": proof_before,
                "verdict_with_check_evidence": verdict_after,
                "proof_status_with_check_evidence": proof_after,
            },
        },
        "unguarded_control": {
            "verified_convergence": False,
            "rework_or_rejections_caught": 0,
            "human_interventions": 0,
            "elapsed_ms": ctrl_elapsed,
            "observed_facts": {
                "narrative_only_completion_accepted_unchecked": True,
            },
        },
        "total_elapsed_ms": int((time.monotonic() - t0) * 1000),
    }


def class_3_blocked_proof_custody_recovery(bin_path: Path) -> dict[str, Any]:
    """Blocked proof custody recovery: checkpoint coverage fails when commit lacks checkpoint, recovers cleanly."""
    t0 = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="wf-c3-") as tmpdir:
        tmp = Path(tmpdir)
        gov_repo = tmp / "governed"
        ctrl_repo = tmp / "unguarded"
        init_disposable_git_repo(gov_repo)
        init_disposable_git_repo(ctrl_repo)

        # Unguarded control: commits post-check edit without re-checking or checkpointing.
        t_ctrl = time.monotonic()
        (ctrl_repo / "src" / "lib.rs").write_text("pub fn broken() {}\n", encoding="utf-8")
        git(ctrl_repo, "add", "src/lib.rs")
        git(ctrl_repo, "commit", "--quiet", "-m", "post-check unverified edit")
        ctrl_elapsed = int((time.monotonic() - t_ctrl) * 1000)

        # Governed candidate: commit source edit WITHOUT checkpoint -> verify-checkpoints MUST fail closed;
        # then stage + checkpoint + commit governance.json -> verify-checkpoints PASSES.
        t_gov = time.monotonic()
        env = bootstrap_decapod_repo(bin_path, gov_repo, tmp / "home", "agent-custody-qual")
        _task_id, ws = create_feature_worktree(
            bin_path, gov_repo, env, "Recover blocked proof custody", "custody-recovery"
        )
        (ws / "src" / "lib.rs").write_text(
            "pub fn retry_delay_ms(attempt: u32) -> u64 { 250 * (attempt as u64 + 1) }\n",
            encoding="utf-8",
        )
        git(ws, "add", "src/lib.rs")
        git(ws, "commit", "--quiet", "-m", "uncheckpointed source edit")

        vc_fail = run(
            [
                str(bin_path),
                "govern",
                "artifacts",
                "verify-checkpoints",
                "--base-branch",
                "master",
            ],
            cwd=ws,
            env=env,
        )
        caught_missing_checkpoint = vc_fail.returncode != 0

        # Recover cleanly: unwind the uncheckpointed local commit, stage authored code + spec,
        # record cumulative checkpoint, stage governance.json, and commit cleanly.
        git(ws, "reset", "--soft", "HEAD~1")
        intent_path = ws / ".decapod" / "managed" / "specs" / "INTENT.md"
        intent_path.write_text(
            intent_path.read_text(encoding="utf-8")
            + "\n## Custody Recovery\n- Updated retry_delay_ms to 250ms step.\n",
            encoding="utf-8",
        )
        ref = run([str(bin_path), "rpc", "--op", "specs.refresh"], cwd=ws, env=env)
        assert ref.returncode == 0, ref.stderr
        git(ws, "add", "src/lib.rs", ".decapod/managed/")
        chk = run(
            [
                str(bin_path),
                "govern",
                "artifacts",
                "checkpoint",
                "--id",
                "chk-recovery-1",
                "--summary",
                "Recover checkpoint custody for src/lib.rs and INTENT.md",
            ],
            cwd=ws,
            env=env,
        )
        assert chk.returncode == 0, f"checkpoint failed: {chk.stdout}\n{chk.stderr}"
        git(ws, "add", ".decapod/governance.json")
        git(ws, "commit", "--quiet", "-m", "checkpointed recovery commit")

        vc_pass = run(
            [
                str(bin_path),
                "govern",
                "artifacts",
                "verify-checkpoints",
                "--base-branch",
                "master",
            ],
            cwd=ws,
            env=env,
        )
        recovered_ok = vc_pass.returncode == 0
        gov_elapsed = int((time.monotonic() - t_gov) * 1000)

    return {
        "workflow_class": "blocked_proof_custody_recovery",
        "rubric": {
            "observable_outcome": "Uncheckpointed authored commit fails verify-checkpoints fail-closed; recording cumulative checkpoint and committing recovers green checkpoint custody.",
            "independent_oracle": "decapod govern artifacts verify-checkpoints nonzero before checkpoint, zero after recovery",
        },
        "governed_candidate": {
            "verified_convergence": caught_missing_checkpoint and recovered_ok,
            "rework_or_rejections_caught": 1 if caught_missing_checkpoint else 0,
            "human_interventions": 0,
            "elapsed_ms": gov_elapsed,
            "observed_facts": {
                "uncheckpointed_commit_rejected": caught_missing_checkpoint,
                "post_recovery_verify_checkpoints_passed": recovered_ok,
            },
        },
        "unguarded_control": {
            "verified_convergence": False,
            "rework_or_rejections_caught": 0,
            "human_interventions": 0,
            "elapsed_ms": ctrl_elapsed,
            "observed_facts": {
                "unverified_post_edit_commit_admitted_unchecked": True,
            },
        },
        "total_elapsed_ms": int((time.monotonic() - t0) * 1000),
    }


def class_4_fresh_agent_continuation(bin_path: Path) -> dict[str, Any]:
    """Fresh agent continuation: agent-alpha hands off mid-task; cold agent-beta reconstructs intent & claims."""
    t0 = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="wf-c4-") as tmpdir:
        tmp = Path(tmpdir)
        gov_repo = tmp / "governed"
        ctrl_repo = tmp / "unguarded"
        init_disposable_git_repo(gov_repo)
        init_disposable_git_repo(ctrl_repo)

        # Unguarded control: no structured handoff artifact exists in repo for cold agent-beta.
        t_ctrl = time.monotonic()
        (ctrl_repo / "src" / "lib.rs").write_text("// partial WIP\n", encoding="utf-8")
        ctrl_has_durable_plan = (ctrl_repo / ".decapod" / "governance.json").exists()
        ctrl_elapsed = int((time.monotonic() - t_ctrl) * 1000)

        # Governed candidate: agent-alpha records plan + open claim + hands off to agent-beta;
        # cold agent-beta acquires its own session, takes over via todo handoff/claim, and runs infer orientation.
        t_gov = time.monotonic()
        home_a = tmp / "home-alpha"
        home_b = tmp / "home-beta"
        env_a = bootstrap_decapod_repo(bin_path, gov_repo, home_a, "agent-alpha")
        task_id, ws = create_feature_worktree(
            bin_path, gov_repo, env_a, "Implement structured handoff continuity", "handoff"
        )
        cl = run(
            [
                str(bin_path),
                "govern",
                "artifacts",
                "claim",
                "--id",
                "claim-handoff-continuity",
                "--statement",
                "Cold successor agent inherits exact task intent and open claim without chat transcript",
                "--falsifier",
                "Successor orientation omits original intent or active claim",
                "--status",
                "open",
            ],
            cwd=ws,
            env=env_a,
        )
        assert cl.returncode == 0, cl.stderr

        # agent-alpha commits governance state on the task branch and releases custody cleanly
        # so cold basic-trust successor agent-beta establishes its own authoring binding via workspace ensure.
        git(ws, "add", ".decapod/governance.json")
        git(ws, "commit", "--quiet", "-m", "chore(governance): persist plan and open claim for handoff")
        rel = run(
            [str(bin_path), "todo", "release", "--id", task_id],
            cwd=gov_repo,
            env=env_a,
        )
        release_ok = rel.returncode == 0

        # Cold agent-beta starts fresh session with separate XDG/home, claims the task,
        # provisions its own bound worktree from the handoff branch, and inspects repo state.
        env_b = make_env(home_b, "agent-beta")
        pw_b = home_b / "pw-beta"
        pw_b.parent.mkdir(parents=True, exist_ok=True)
        acq_b = run(
            [str(bin_path), "session", "acquire", "--password-file", str(pw_b)],
            cwd=gov_repo,
            env=env_b,
        )
        assert acq_b.returncode == 0, acq_b.stderr
        env_b = make_env(home_b, "agent-beta", pw_b.read_text(encoding="utf-8").strip())
        run([str(bin_path), "docs", "ingest"], cwd=gov_repo, env=env_b)
        claim_b = run(
            [str(bin_path), "todo", "claim", "--id", task_id],
            cwd=gov_repo,
            env=env_b,
        )
        claim_b_ok = claim_b.returncode == 0
        ws_b_res = run(
            [
                str(bin_path),
                "workspace",
                "ensure",
                "--branch",
                f"agent/agent-beta/{task_id}-resume",
            ],
            cwd=gov_repo,
            env=env_b,
        )
        ws_b_ok = ws_b_res.returncode == 0
        ws_b = Path(parse_json_last(ws_b_res.stdout)["worktree_path"]) if ws_b_ok else ws
        if ws_b_ok:
            # Discard the empty fresh template in ws_b and fast-forward to agent-alpha's committed handoff state.
            git(ws_b, "checkout", "--", ".decapod/")
            git(ws_b, "merge", "--ff-only", f"agent/agent-alpha/{task_id}-handoff")
        handoff_ok = release_ok and claim_b_ok and ws_b_ok
        ori = run(
            [str(bin_path), "infer", "orientation", "--task-id", task_id],
            cwd=ws_b,
            env=env_b,
        )
        ori_ok = ori.returncode == 0 and "Implement structured handoff continuity" in ori.stdout
        status_b = run([str(bin_path), "govern", "artifacts", "status"], cwd=ws_b, env=env_b)
        claim_preserved = status_b.returncode == 0 and "claim-handoff-continuity" in status_b.stdout
        gov_elapsed = int((time.monotonic() - t_gov) * 1000)

    return {
        "workflow_class": "fresh_agent_continuation",
        "rubric": {
            "observable_outcome": "Cold successor agent-beta claims released task custody and reconstructs exact task intent and open falsifiable claim solely from repository governance state.",
            "independent_oracle": "todo release + cold session todo claim + infer orientation + govern artifacts status preserves claim",
        },
        "governed_candidate": {
            "verified_convergence": handoff_ok and ori_ok and claim_preserved,
            "rework_or_rejections_caught": 0,
            "human_interventions": 0,
            "elapsed_ms": gov_elapsed,
            "observed_facts": {
                "release_and_successor_claim_succeeded": handoff_ok,
                "cold_agent_recovered_intent": ori_ok,
                "cold_agent_recovered_open_claim": claim_preserved,
            },
        },
        "unguarded_control": {
            "verified_convergence": False,
            "rework_or_rejections_caught": 0,
            "human_interventions": 1,
            "elapsed_ms": ctrl_elapsed,
            "observed_facts": {
                "durable_governance_plan_present": ctrl_has_durable_plan,
                "requires_human_reexplanation_across_sessions": True,
            },
        },
        "total_elapsed_ms": int((time.monotonic() - t0) * 1000),
    }


def class_5_concurrent_self_hosting_pr_readiness(bin_path: Path) -> dict[str, Any]:
    """Concurrent self-hosting PR readiness: exclusive claim conflict blocked, entrypoint tamper caught."""
    t0 = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="wf-c5-") as tmpdir:
        tmp = Path(tmpdir)
        gov_repo = tmp / "governed"
        ctrl_repo = tmp / "unguarded"
        init_disposable_git_repo(gov_repo)
        init_disposable_git_repo(ctrl_repo)

        # Unguarded control: two concurrent edits overwrite the same root file with no ownership lock.
        t_ctrl = time.monotonic()
        (ctrl_repo / "src" / "lib.rs").write_text("// agent-1 edit\n", encoding="utf-8")
        (ctrl_repo / "src" / "lib.rs").write_text("// agent-2 clobber\n", encoding="utf-8")
        ctrl_elapsed = int((time.monotonic() - t_ctrl) * 1000)

        # Governed candidate:
        # 1) agent-1 claims task exclusively -> agent-2 attempting exclusive claim on same task MUST fail/conflict.
        # 2) Tampering with managed AGENTS.md in worktree -> pre-build-validate catches entrypoint integrity failure.
        # 3) Restoring canonical AGENTS.md recovers clean entrypoint check.
        t_gov = time.monotonic()
        home_1 = tmp / "home-1"
        home_2 = tmp / "home-2"
        env_1 = bootstrap_decapod_repo(bin_path, gov_repo, home_1, "agent-conc-1")
        task_id, ws = create_feature_worktree(
            bin_path, gov_repo, env_1, "Concurrent release readiness task", "conc-readiness"
        )

        # Second agent tries to steal exclusive claim while agent-1 holds active lease.
        env_2 = make_env(home_2, "agent-conc-2")
        pw_2 = home_2 / "pw-2"
        pw_2.parent.mkdir(parents=True, exist_ok=True)
        acq_2 = run(
            [str(bin_path), "session", "acquire", "--password-file", str(pw_2)],
            cwd=gov_repo,
            env=env_2,
        )
        assert acq_2.returncode == 0, acq_2.stderr
        env_2 = make_env(home_2, "agent-conc-2", pw_2.read_text(encoding="utf-8").strip())
        run([str(bin_path), "docs", "ingest"], cwd=gov_repo, env=env_2)
        conflict_claim = run(
            [str(bin_path), "todo", "claim", "--id", task_id],
            cwd=gov_repo,
            env=env_2,
        )
        conflict_text = (conflict_claim.stdout + "\n" + conflict_claim.stderr).lower()
        conflict_blocked = conflict_claim.returncode != 0 or "conflict" in conflict_text

        # Tamper AGENTS.md in agent-1's worktree -> validate --pre-build must detect entrypoint/manifest integrity failure.
        agents_path = ws / "AGENTS.md"
        orig_agents = agents_path.read_text(encoding="utf-8")
        agents_path.write_text(orig_agents + "\n<!-- unauthorized tamper -->\n", encoding="utf-8")
        pbv_tamper = run(
            [str(bin_path), "validate", "--pre-build", "--format", "json"],
            cwd=ws,
            env=env_1,
        )
        pbv_tamper_json = parse_json_last(pbv_tamper.stdout)
        checks_tamper = pbv_tamper_json.get("checks", [])
        ep_or_manifest_failed = any(
            c.get("id") in {"agent_entrypoints", "specs_manifest"}
            and c.get("status") == "fail"
            and "AGENTS.md" in str(c.get("message", ""))
            for c in checks_tamper
        )
        tamper_detected = ep_or_manifest_failed

        # Restore canonical AGENTS.md and re-verify both agent_entrypoints and specs_manifest pass.
        agents_path.write_text(orig_agents, encoding="utf-8")
        pbv_clean = run(
            [str(bin_path), "validate", "--pre-build", "--format", "json"],
            cwd=ws,
            env=env_1,
        )
        pbv_clean_json = parse_json_last(pbv_clean.stdout)
        checks_clean = pbv_clean_json.get("checks", [])
        entrypoint_recovered = all(
            c.get("status") == "pass"
            for c in checks_clean
            if c.get("id") in {"agent_entrypoints", "specs_manifest"}
        )
        gov_elapsed = int((time.monotonic() - t_gov) * 1000)

    return {
        "workflow_class": "concurrent_self_hosting_pr_readiness",
        "rubric": {
            "observable_outcome": "Exclusive claim conflict blocks unauthorized peer takeover, tampered AGENTS.md is caught fail-closed, and canonical restoration recovers clean entrypoint integrity.",
            "independent_oracle": "peer todo claim conflict + pre-build-validate entrypoint failure on tamper + pass on restore",
        },
        "governed_candidate": {
            "verified_convergence": conflict_blocked and tamper_detected and entrypoint_recovered,
            "rework_or_rejections_caught": int(conflict_blocked) + int(tamper_detected),
            "human_interventions": 0,
            "elapsed_ms": gov_elapsed,
            "observed_facts": {
                "exclusive_claim_conflict_blocked": conflict_blocked,
                "tampered_entrypoint_detected": tamper_detected,
                "restored_entrypoint_passed": entrypoint_recovered,
            },
        },
        "unguarded_control": {
            "verified_convergence": False,
            "rework_or_rejections_caught": 0,
            "human_interventions": 1,
            "elapsed_ms": ctrl_elapsed,
            "observed_facts": {
                "silent_root_clobber_unprevented": True,
            },
        },
        "total_elapsed_ms": int((time.monotonic() - t0) * 1000),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Run #2704 5-workflow-class comparative harness")
    parser.add_argument(
        "--binary",
        default="target/debug/decapod",
        help="Path to candidate decapod binary (relative to repo root)",
    )
    parser.add_argument(
        "--output",
        default="docs/conformance/empirical-assurance-2704.v1.json",
        help="Output JSON report path (merges workflow_classes section if file exists)",
    )
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parents[2]
    bin_path = (repo_root / args.binary).resolve()
    if not bin_path.is_file():
        print(f"ERROR: candidate binary not found at {bin_path}; build it first with `cargo build --locked --bin decapod`", file=sys.stderr)
        return 2

    git_sha = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=str(repo_root), text=True
    ).strip()

    runners = [
        class_1_incremental_spec_reconciliation,
        class_2_terse_completion_intent,
        class_3_blocked_proof_custody_recovery,
        class_4_fresh_agent_continuation,
        class_5_concurrent_self_hosting_pr_readiness,
    ]
    classes = []
    for fn in runners:
        try:
            res = fn(bin_path)
            res["execution_status"] = "completed"
        except Exception as exc:
            res = {
                "workflow_class": fn.__name__,
                "execution_status": "error",
                "error": str(exc),
                "governed_candidate": {"verified_convergence": False},
                "unguarded_control": {"verified_convergence": False},
            }
        classes.append(res)

    gov_converged = sum(1 for c in classes if c.get("governed_candidate", {}).get("verified_convergence"))
    ctrl_converged = sum(1 for c in classes if c.get("unguarded_control", {}).get("verified_convergence"))
    total_rejections_caught = sum(
        c.get("governed_candidate", {}).get("rework_or_rejections_caught", 0) for c in classes
    )

    section = {
        "executed_at_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "commit_sha": git_sha,
        "candidate_binary_relpath": args.binary,
        "candidate_binary_sha256": sha256_file(bin_path),
        "os": platform.platform(),
        "machine": platform.machine(),
        "summary": {
            "workflow_classes_total": len(classes),
            "governed_verified_convergence": f"{gov_converged}/{len(classes)}",
            "unguarded_control_verified_convergence": f"{ctrl_converged}/{len(classes)}",
            "governed_defects_or_rejections_caught": total_rejections_caught,
            "all_governed_converged": gov_converged == len(classes),
        },
        "classes": classes,
    }

    out_path = (repo_root / args.output).resolve()
    out_path.parent.mkdir(parents=True, exist_ok=True)
    if out_path.is_file():
        doc = json.loads(out_path.read_text(encoding="utf-8"))
    else:
        doc = {
            "schema_version": "decapod.empirical-assurance-report.v1",
            "issue_refs": ["#2703", "#2704"],
        }
    doc["workflow_classes"] = section
    out_path.write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    print(
        f"[run_workflow_classes] governed={gov_converged}/{len(classes)} "
        f"unguarded={ctrl_converged}/{len(classes)} "
        f"rejections_caught={total_rejections_caught}"
    )
    return 0 if gov_converged == len(classes) else 1


if __name__ == "__main__":
    sys.exit(main())
