import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from enokqa import health


class HealthEvaluatorTests(unittest.TestCase):
    def setUp(self):
        self.claim = health.Claim("claim", "proof", "FACT")

    def event(self, event_id, ts, result="pass", sla=60, claim_id="claim"):
        return health.ProofEvent(event_id, claim_id, ts, "python unittest", result, sla)

    def test_no_events_and_current_pass(self):
        self.assertEqual(health.compute_health(self.claim, [], 1000)[0], health.HealthState.ASSERTED)
        self.assertEqual(health.compute_health(self.claim, [self.event("p", "1000Z")], 1060)[0],
                         health.HealthState.VERIFIED)

    def test_latest_failure_dominates_and_later_pass_recovers(self):
        events = [self.event("old", "999Z", "pass"), self.event("new", "1000Z", "fail")]
        self.assertEqual(health.compute_health(self.claim, events, 1001)[0], health.HealthState.CONTRADICTED)
        events.append(self.event("recovery", "1001Z", "pass"))
        self.assertEqual(health.compute_health(self.claim, events, 1002)[0], health.HealthState.VERIFIED)

    def test_tied_failure_and_unknown_results_are_order_independent(self):
        tied = [self.event("pass", "1000Z"), self.event("fail", "1000Z", "fail")]
        self.assertEqual(health.compute_health(self.claim, tied, 1001)[0], health.HealthState.CONTRADICTED)
        self.assertEqual(health.compute_health(self.claim, list(reversed(tied)), 1001)[0],
                         health.HealthState.CONTRADICTED)
        unknown = [self.event("old", "999Z"), self.event("unknown", "1000Z", "skipped")]
        self.assertEqual(health.compute_health(self.claim, unknown, 1001)[0], health.HealthState.ASSERTED)

    def test_tied_passes_use_shortest_sla_and_exact_expiry_is_inclusive(self):
        tied = [self.event("long", "1000Z", sla=3600), self.event("short", "1000Z", sla=60)]
        self.assertEqual(health.compute_health(self.claim, tied, 1060)[0], health.HealthState.VERIFIED)
        self.assertEqual(health.compute_health(self.claim, tied, 1061)[0], health.HealthState.STALE)

    def test_invalid_future_mismatched_and_overflowing_inputs_fail_closed(self):
        for ts in ("", "bad", "-1Z", "1000.5Z", "9223372036854775808Z"):
            self.assertEqual(health.compute_health(self.claim, [self.event("bad", ts)], 1000)[0],
                             health.HealthState.ASSERTED, ts)
        self.assertEqual(health.compute_health(self.claim, [self.event("future", "1001Z")], 1000)[0],
                         health.HealthState.ASSERTED)
        self.assertEqual(health.compute_health(self.claim, [self.event("wrong", "1000Z", claim_id="other")], 1000)[0],
                         health.HealthState.ASSERTED)
        self.assertEqual(health.compute_health(self.claim, [self.event("overflow", "9223372036854775807Z", sla=1)],
                                               9223372036854775807)[0], health.HealthState.ASSERTED)

    def test_database_derives_from_events_not_cache_and_resolves_unique_subject(self):
        with tempfile.TemporaryDirectory() as tmp:
            db = str(Path(tmp) / "health.db")
            health.initialize(db)
            health.add_claim(db, self.claim)
            health.record_proof(db, self.event("p", "1000Z"))
            self.assertEqual(health.derive_health(db, "claim", 1001)[1], health.HealthState.VERIFIED)
            import sqlite3
            with sqlite3.connect(db) as connection:
                connection.execute("INSERT INTO health_cache VALUES ('claim', 'CONTRADICTED', 'poisoned', '1000Z')")
            self.assertEqual(health.derive_health(db, "claim", 1001)[1], health.HealthState.VERIFIED)

    def test_ambiguous_subject_is_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            db = str(Path(tmp) / "health.db")
            health.initialize(db)
            health.add_claim(db, health.Claim("a", "same", "FACT"))
            health.add_claim(db, health.Claim("b", "same", "FACT"))
            with self.assertRaisesRegex(ValueError, "HEALTH_CLAIM_AMBIGUOUS"):
                health.derive_health(db, "same", 1000)

    def test_utf8_bounds_and_nul_are_rejected_without_truncation(self):
        with tempfile.TemporaryDirectory() as tmp:
            db = str(Path(tmp) / "health.db")
            health.initialize(db)
            with self.assertRaisesRegex(ValueError, "STORAGE_CONTRACT_VIOLATION"):
                health.add_claim(db, health.Claim("x", "🦀" * 257, "FACT"))
            with self.assertRaisesRegex(ValueError, "NUL"):
                health.add_claim(db, health.Claim("x", "bad\0subject", "FACT"))


class CliTests(unittest.TestCase):
    def test_end_to_end_cli_and_json_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            db = str(Path(tmp) / "enokqa.db")
            env = dict(os.environ, PYTHONPATH=str(Path(__file__).resolve().parents[2] / "python"))
            def run(*args):
                return subprocess.run([sys.executable, "-m", "enokqa", *args], env=env,
                                      text=True, capture_output=True)
            self.assertEqual(run("health", "init", "--db", db).returncode, 0)
            self.assertEqual(run("health", "claim", "--db", db, "--id", "c1", "--subject", "subject",
                                 "--kind", "FACT").returncode, 0)
            self.assertEqual(run("health", "proof", "--db", db, "--claim-id", "c1", "--surface", "unit",
                                 "--result", "pass", "--timestamp", "1000Z", "--sla", "60").returncode, 0)
            result = run("health", "get", "--db", db, "--id", "c1", "--now", "1060")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(json.loads(result.stdout)["health"], "VERIFIED")
            expired = run("health", "get", "--db", db, "--id", "c1", "--now", "1061")
            self.assertEqual(expired.returncode, 1)
            self.assertEqual(json.loads(expired.stdout)["health"], "STALE")


if __name__ == "__main__":
    unittest.main()
