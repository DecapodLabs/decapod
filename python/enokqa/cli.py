"""Small stdlib CLI for the first ENOKQA Python subsystem."""

from __future__ import annotations

import argparse
import json
import sqlite3
import sys
import time

from . import __version__
from . import health


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="enokqa", description="ENOKQA Python governance runtime")
    parser.add_argument("--version", action="version", version=f"enokqa {__version__}")
    commands = parser.add_subparsers(dest="command", required=True)
    status = commands.add_parser("health", help="claims and proof-backed health")
    health_commands = status.add_subparsers(dest="health_command", required=True)

    init = health_commands.add_parser("init", help="initialize the health database")
    init.add_argument("--db", default=".enokqa/health.db")

    claim = health_commands.add_parser("claim", help="record a claim")
    claim.add_argument("--db", default=".enokqa/health.db")
    claim.add_argument("--id", required=True)
    claim.add_argument("--subject", required=True)
    claim.add_argument("--kind", required=True)
    claim.add_argument("--provenance", default="")

    proof = health_commands.add_parser("proof", help="record a proof observation")
    proof.add_argument("--db", default=".enokqa/health.db")
    proof.add_argument("--claim-id", required=True)
    proof.add_argument("--surface", required=True)
    proof.add_argument("--result", required=True)
    proof.add_argument("--sla", type=int, default=3600)
    proof.add_argument("--event-id")
    proof.add_argument("--timestamp", help="epoch seconds, optionally suffixed with Z; defaults to now")

    get = health_commands.add_parser("get", help="derive current health from proof events")
    get.add_argument("--db", default=".enokqa/health.db")
    get.add_argument("--id", required=True, help="exact claim ID or unique subject")
    get.add_argument("--now", type=int, help="evaluation epoch seconds (defaults to current time)")

    listing = health_commands.add_parser("list", help="derive health for every claim")
    listing.add_argument("--db", default=".enokqa/health.db")
    listing.add_argument("--now", type=int)
    return parser


def _emit(value: object) -> None:
    print(json.dumps(value, indent=2, sort_keys=True))


def main(argv: list[str] | None = None) -> int:
    args = _parser().parse_args(argv)
    try:
        if args.health_command == "init":
            from pathlib import Path
            Path(args.db).parent.mkdir(parents=True, exist_ok=True)
            health.initialize(args.db)
            _emit({"status": "ok", "database": args.db})
        elif args.health_command == "claim":
            health.initialize(args.db)
            health.add_claim(args.db, health.Claim(args.id, args.subject, args.kind, args.provenance))
            _emit({"status": "ok", "claim_id": args.id})
        elif args.health_command == "proof":
            health.initialize(args.db)
            event_id = args.event_id or f"python-{time.time_ns()}"
            timestamp = args.timestamp or f"{int(time.time())}Z"
            health.record_proof(args.db, health.ProofEvent(
                event_id, args.claim_id, timestamp, args.surface, args.result, args.sla
            ))
            _emit({"status": "ok", "event_id": event_id, "claim_id": args.claim_id})
        elif args.health_command == "get":
            result = health.derive_health(args.db, args.id, args.now)
            if result is None:
                raise ValueError(f"HEALTH_CLAIM_NOT_FOUND: claim '{args.id}' was not found")
            claim_id, state, reason = result
            _emit({"claim_id": claim_id, "health": state.value, "reason": reason})
            return 0 if state is health.HealthState.VERIFIED else 1
        elif args.health_command == "list":
            _emit([{"claim_id": claim_id, "health": state.value, "reason": reason}
                   for claim_id, state, reason in health.list_health(args.db, args.now)])
        return 0
    except (OSError, sqlite3.Error, ValueError) as error:
        print(str(error), file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
