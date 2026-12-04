"""Claims and proof-backed health status.

This first Python slice preserves the health evaluator's deterministic rules:
latest epoch wins, tied failures dominate, unknown outcomes never reuse an old
pass, invalid/future timestamps fail closed, and every tied pass SLA applies.
Storage is deliberately isolated at the caller-provided SQLite path.
"""

from __future__ import annotations

from dataclasses import dataclass
from enum import StrEnum
import sqlite3
import time
from typing import Iterable

MAX_ID_BYTES = 128
MAX_TITLE_BYTES = 1_024
MAX_PATH_OR_REF_BYTES = 4_096
MAX_ENUM_TOKEN_BYTES = 64
I64_MAX = (1 << 63) - 1
I64_MIN = -(1 << 63)


class HealthState(StrEnum):
    ASSERTED = "ASSERTED"
    STALE = "STALE"
    CONTRADICTED = "CONTRADICTED"
    VERIFIED = "VERIFIED"


class AutonomyTier(StrEnum):
    UNTRUSTED = "untrusted"
    BASIC = "basic"
    VERIFIED = "verified"
    CORE = "core"


@dataclass(frozen=True)
class Claim:
    id: str
    subject: str
    kind: str
    provenance: str = ""
    created_at: str = ""


@dataclass(frozen=True)
class ProofEvent:
    event_id: str
    claim_id: str
    ts: str
    surface: str
    result: str
    sla_seconds: int


@dataclass(frozen=True)
class AutonomyStatus:
    actor_id: str
    tier: AutonomyTier
    success_count: int
    failure_count: int
    reasons: tuple[str, ...]


def _validate_text(field: str, value: str, maximum: int, *, required: bool = False) -> None:
    if "\x00" in value:
        raise ValueError(f"STORAGE_CONTRACT_VIOLATION: field '{field}' contains forbidden NUL")
    if required and not value.strip():
        raise ValueError(f"STORAGE_CONTRACT_VIOLATION: field '{field}' must not be empty")
    size = len(value.encode("utf-8"))
    if size > maximum:
        raise ValueError(
            f"STORAGE_CONTRACT_VIOLATION: field '{field}' exceeds UTF-8 byte bound "
            f"({size} bytes > {maximum} max bytes)"
        )


def _epoch(ts: str) -> int | None:
    raw = ts[:-1] if ts.endswith("Z") else ts
    if not raw or not raw.isascii() or not raw.isdigit():
        return None
    try:
        value = int(raw)
    except ValueError:
        return None
    return value if value <= I64_MAX else None


def compute_health(claim: Claim, events: Iterable[ProofEvent], now_secs: int) -> tuple[HealthState, str]:
    """Compute current health using proof events only; never trust the cache."""
    events = tuple(events)
    if not events:
        return HealthState.ASSERTED, "No proof events recorded"
    if any(event.claim_id != claim.id for event in events):
        return HealthState.ASSERTED, "Proof event belongs to a different claim"

    timed: list[tuple[int, ProofEvent]] = []
    for event in events:
        timestamp = _epoch(event.ts)
        if timestamp is None:
            return HealthState.ASSERTED, "Invalid proof timestamp"
        timed.append((timestamp, event))

    latest_ts = max(timestamp for timestamp, _ in timed)
    if latest_ts > now_secs:
        return HealthState.ASSERTED, "Latest proof timestamp is in the future"
    latest = [event for timestamp, event in timed if timestamp == latest_ts]
    if any(event.result == "fail" for event in latest):
        return HealthState.CONTRADICTED, f"Latest proof failed at {latest_ts}Z"
    if any(event.result != "pass" for event in latest):
        return HealthState.ASSERTED, "Latest proof has an unknown result"

    earliest_expiry = I64_MAX
    for event in latest:
        if event.sla_seconds < 0 or event.sla_seconds > I64_MAX - latest_ts:
            return HealthState.ASSERTED, "Latest proof has an invalid SLA"
        earliest_expiry = min(earliest_expiry, latest_ts + event.sla_seconds)
    if now_secs > earliest_expiry:
        return HealthState.STALE, f"Last passing proof ({latest_ts}Z) expired SLA"
    return HealthState.VERIFIED, f"Valid proof recorded at {latest_ts}Z"


_SCHEMA = """
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS claims (
    id TEXT PRIMARY KEY,
    subject TEXT NOT NULL,
    kind TEXT NOT NULL,
    provenance TEXT,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS proof_events (
    event_id TEXT PRIMARY KEY,
    claim_id TEXT NOT NULL,
    ts TEXT NOT NULL,
    surface TEXT NOT NULL,
    result TEXT NOT NULL,
    sla_seconds INTEGER NOT NULL,
    FOREIGN KEY(claim_id) REFERENCES claims(id)
);
CREATE INDEX IF NOT EXISTS idx_proof_events_claim_ts ON proof_events(claim_id, ts);
CREATE TABLE IF NOT EXISTS health_cache (
    claim_id TEXT PRIMARY KEY,
    computed_state TEXT NOT NULL,
    reason TEXT,
    updated_at TEXT NOT NULL,
    FOREIGN KEY(claim_id) REFERENCES claims(id)
);
"""


def initialize(db_path: str) -> None:
    with sqlite3.connect(db_path) as connection:
        connection.executescript(_SCHEMA)


def add_claim(db_path: str, claim: Claim) -> None:
    _validate_text("id", claim.id, MAX_ID_BYTES)
    _validate_text("subject", claim.subject, MAX_TITLE_BYTES)
    _validate_text("kind", claim.kind, MAX_ENUM_TOKEN_BYTES)
    _validate_text("provenance", claim.provenance, MAX_PATH_OR_REF_BYTES)
    with sqlite3.connect(db_path) as connection:
        connection.execute(
            "INSERT INTO claims(id, subject, kind, provenance, created_at) VALUES (?, ?, ?, ?, ?)",
            (claim.id, claim.subject, claim.kind, claim.provenance, claim.created_at or f"{int(time.time())}Z"),
        )


def record_proof(db_path: str, event: ProofEvent) -> None:
    _validate_text("claim_id", event.claim_id, MAX_ID_BYTES)
    _validate_text("surface", event.surface, MAX_PATH_OR_REF_BYTES)
    _validate_text("result", event.result, MAX_ENUM_TOKEN_BYTES)
    _validate_text("event_id", event.event_id, MAX_ID_BYTES, required=True)
    if not I64_MIN <= event.sla_seconds <= I64_MAX:
        raise ValueError("STORAGE_CONTRACT_VIOLATION: SLA is outside signed 64-bit range")
    with sqlite3.connect(db_path) as connection:
        connection.execute(
            "INSERT INTO proof_events(event_id, claim_id, ts, surface, result, sla_seconds) "
            "VALUES (?, ?, ?, ?, ?, ?)",
            (event.event_id, event.claim_id, event.ts, event.surface, event.result, event.sla_seconds),
        )


def _load_claim(row: tuple[object, ...]) -> Claim:
    return Claim(str(row[0]), str(row[1]), str(row[2]), str(row[3] or ""), str(row[4]))


def _load_events(connection: sqlite3.Connection, claim_id: str) -> list[ProofEvent]:
    rows = connection.execute(
        "SELECT event_id, claim_id, ts, surface, result, sla_seconds "
        "FROM proof_events WHERE claim_id = ?",
        (claim_id,),
    )
    return [ProofEvent(str(*row[:1]), str(row[1]), str(row[2]), str(row[3]), str(row[4]), int(row[5])) for row in rows]


def derive_health(db_path: str, claim_ref: str, now_secs: int | None = None) -> tuple[str, HealthState, str] | None:
    """Resolve exact IDs before subject aliases; reject ambiguous aliases."""
    now = int(time.time()) if now_secs is None else now_secs
    with sqlite3.connect(db_path) as connection:
        connection.row_factory = sqlite3.Row
        row = connection.execute(
            "SELECT id, subject, kind, provenance, created_at FROM claims WHERE id = ?", (claim_ref,)
        ).fetchone()
        if row is None:
            matches = connection.execute(
                "SELECT id, subject, kind, provenance, created_at FROM claims "
                "WHERE subject = ? ORDER BY id LIMIT 2", (claim_ref,)
            ).fetchall()
            if len(matches) > 1:
                raise ValueError(
                    f"HEALTH_CLAIM_AMBIGUOUS: subject '{claim_ref}' identifies multiple claims; use an exact claim ID"
                )
            if not matches:
                return None
            row = matches[0]
        claim = _load_claim(tuple(row))
        state, reason = compute_health(claim, _load_events(connection, claim.id), now)
        return claim.id, state, reason


def get_health(db_path: str, claim_ref: str, now_secs: int | None = None) -> tuple[HealthState, str]:
    resolved = derive_health(db_path, claim_ref, now_secs)
    if resolved is None:
        raise ValueError(f"HEALTH_CLAIM_NOT_FOUND: claim '{claim_ref}' was not found")
    claim_id, state, reason = resolved
    now = int(time.time()) if now_secs is None else now_secs
    with sqlite3.connect(db_path) as connection:
        connection.execute(
            "INSERT OR REPLACE INTO health_cache(claim_id, computed_state, reason, updated_at) "
            "VALUES (?, ?, ?, ?)",
            (claim_id, state.value, reason, f"{now}Z"),
        )
    return state, reason


def list_health(db_path: str, now_secs: int | None = None) -> list[tuple[str, HealthState, str]]:
    now = int(time.time()) if now_secs is None else now_secs
    with sqlite3.connect(db_path) as connection:
        rows = connection.execute(
            "SELECT id, subject, kind, provenance, created_at FROM claims ORDER BY id"
        ).fetchall()
        return [
            (claim.id, *compute_health(claim, _load_events(connection, claim.id), now))
            for claim in map(_load_claim, rows)
        ]


def autonomy_status(db_path: str, actor_id: str, known_actors: set[str], now_secs: int | None = None) -> AutonomyStatus:
    if actor_id not in known_actors | {"decapod"}:
        raise ValueError(f"HEALTH_ACTOR_NO_AUDIT: actor '{actor_id}' has no audit history")
    health = list_health(db_path, now_secs)
    successes = sum(state is HealthState.VERIFIED for _, state, _ in health)
    failures = sum(state is HealthState.CONTRADICTED for _, state, _ in health)
    if failures:
        return AutonomyStatus(actor_id, AutonomyTier.BASIC, successes, failures,
                              ("Contradicted claims detected; restricted to Basic",))
    if successes >= 5:
        return AutonomyStatus(actor_id, AutonomyTier.VERIFIED, successes, failures,
                              (f"Verified success count ({successes}) exceeds threshold",))
    return AutonomyStatus(actor_id, AutonomyTier.BASIC, successes, failures,
                          ("Insufficient verified history for Verified tier",))
