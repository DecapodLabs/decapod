#!/usr/bin/env python3
"""Independent frozen-holdout replay verifier (#2703/#2704).

Consumes ONLY the frozen holdout definitions in contracts.v1.json and the
published commands, executes every held-out case in a fresh disposable copy
with fresh pre/post clean baselines, compares observed verdicts against the
recorded campaign receipt, and emits an independent replay receipt JSON.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

from run_campaign import capture_provenance, execute_cases


def main() -> int:
    parser = argparse.ArgumentParser(description="Independently replay #2703 frozen holdout")
    parser.add_argument(
        "--contracts",
        default="tests/verification_qualification_2703/contracts.v1.json",
        help="Path to frozen contracts JSON",
    )
    parser.add_argument(
        "--campaign-receipt",
        default="docs/conformance/empirical-assurance-2704.v1.json",
        help="Path to recorded campaign receipt JSON to compare against",
    )
    parser.add_argument(
        "--output",
        default="docs/conformance/empirical-assurance-2704-replay.json",
        help="Output independent replay receipt JSON",
    )
    parser.add_argument("--repeats", type=int, default=2, help="Repeat runs per held-out case")
    parser.add_argument("--timeout", type=int, default=600, help="Per-command timeout seconds")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parents[2]
    contracts_path = (repo_root / args.contracts).resolve()
    campaign_path = (repo_root / args.campaign_receipt).resolve()

    contracts = json.loads(contracts_path.read_text(encoding="utf-8"))
    campaign = json.loads(campaign_path.read_text(encoding="utf-8"))

    holdout_cases = [c for c in contracts["cases"] if c["split"] == "frozen_holdout"]
    provenance = capture_provenance(repo_root, contracts_path, contracts["seed"])
    execution = execute_cases(repo_root, contracts, holdout_cases, args.repeats, args.timeout)

    recorded_by_id = {
        c["id"]: c for c in campaign.get("mutation_campaign", {}).get("cases", [])
    }

    comparisons = []
    matched = 0
    for obs in execution["cases"]:
        rec = recorded_by_id.get(obs["id"])
        rec_verdict = rec["observed_verdict"] if rec else None
        verdict_match = rec_verdict == obs["observed_verdict"]
        stage_match = (rec.get("rejecting_stage") if rec else None) == obs["rejecting_stage"]
        if verdict_match and stage_match:
            matched += 1
        comparisons.append(
            {
                "id": obs["id"],
                "case_kind": obs["case_kind"],
                "recorded_verdict": rec_verdict,
                "replayed_verdict": obs["observed_verdict"],
                "recorded_stage": rec.get("rejecting_stage") if rec else None,
                "replayed_stage": obs["rejecting_stage"],
                "verdict_match": verdict_match,
                "stage_match": stage_match,
                "repeat_consistent": obs["repeat_consistent"],
                "replayed_evidence_sha256": obs["evidence_sha256"],
            }
        )

    contracts_sha_match = (
        campaign.get("provenance", {}).get("contracts_sha256")
        == provenance["contracts_sha256"]
    )
    commit_sha_match = (
        campaign.get("provenance", {}).get("commit_sha") == provenance["commit_sha"]
    )

    receipt = {
        "schema_version": "decapod.empirical-assurance-holdout-replay.v1",
        "issue_refs": ["#2703", "#2704"],
        "provenance": provenance,
        "campaign_receipt_ref": {
            "path": str(campaign_path.relative_to(repo_root)),
            "recorded_commit_sha": campaign.get("provenance", {}).get("commit_sha"),
            "recorded_contracts_sha256": campaign.get("provenance", {}).get("contracts_sha256"),
            "commit_sha_match": commit_sha_match,
            "contracts_sha_match": contracts_sha_match,
        },
        "replay_summary": {
            "holdout_cases_total": len(holdout_cases),
            "holdout_cases_matched": matched,
            "replay_agreement_ratio": f"{matched}/{len(holdout_cases)}",
            "all_holdout_verdicts_matched": matched == len(holdout_cases),
            "clean_baselines_requalified": execution["summary"]["clean_baselines_requalified"],
            "all_expectations_matched": execution["summary"]["all_expectations_matched"],
        },
        "comparisons": comparisons,
        "holdout_execution": execution,
    }

    out_path = (repo_root / args.output).resolve()
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n", encoding="utf-8")

    ok = (
        receipt["replay_summary"]["all_holdout_verdicts_matched"]
        and receipt["replay_summary"]["clean_baselines_requalified"]
        and contracts_sha_match
        and commit_sha_match
    )
    print(
        f"[replay_holdout] agreement={matched}/{len(holdout_cases)} "
        f"contracts_match={contracts_sha_match} commit_match={commit_sha_match} "
        f"baselines_ok={receipt['replay_summary']['clean_baselines_requalified']}"
    )
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
