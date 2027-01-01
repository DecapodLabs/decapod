"""Offline regression tests for the research and conformance corpus (#2862)."""
import hashlib
import json
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CHECK = runpy.run_path(str(ROOT / "docs/research/verify_research_packages.py"))
SHA = hashlib.sha256(b"session").hexdigest()


class PublicEvidence(unittest.TestCase):
    def test_public_corpus(self):
        self.assertEqual(CHECK["main"](), 0)

    def test_nested_hashes(self):
        for folder in ("research", "conformance"):
            for key in ("sha256", "binary_sha256", "binary_sha256_2694", "SHA-256"):
                for value in (SHA[:-1], SHA + "1", SHA.upper(), SHA + "\n", "f" * 64,
                              "deadbeef" * 8, "not_observed", 42, {}, [], "", None, SHA):
                    with self.subTest(folder=folder, key=key, value=value):
                        errors = CHECK["check_manifest"](
                            {"nested": [{key: value}]}, f"docs/{folder}/nested/example.json")
                        self.assertEqual(bool(errors), value not in (None, SHA))
        with self.assertRaises(ValueError):
            json.loads('{"sha256":"bad","sha256":null}', object_pairs_hook=CHECK["unique_keys"])

    def test_missing_identity_is_a_reason_for_a_null_field_only(self):
        data = {"schema_version": "decapod.outcome-observations.v1",
                "policy_sha256": None, "identity_missing": {"policy_sha256": "not_observed"}}
        check = CHECK["check_manifest"]
        self.assertFalse(check(data, "docs/research/observations.json"))
        data["policy_sha256"] = SHA
        self.assertTrue(check(data, "docs/research/observations.json"))

    def test_metrics_cannot_borrow_another_run_or_summary(self):
        for name in ("run.log", "run.jsonl"):
            raw = {"path": name, "sha256": SHA}
            for key in ("total_tokens", "cost_usd", "duration_ms", "elapsed_s"):
                good = {"transcript": raw, "metrics": {key: 0}}
                for ref in (None, {"path": name}, {"path": name, "sha256": None},
                            {"path": "summary.json", "sha256": SHA}, raw):
                    with self.subTest(name=name, metric=key, binding=ref):
                        row = {key: 1, "summary_sha256": SHA, "transcript": ref}
                        errors = CHECK["check_manifest"](
                            {"runs": [good, row]}, "docs/conformance/qualification.json")
                        self.assertEqual(bool(errors), ref != raw)

    def test_source_regression_clock_requires_stdout_and_stderr_digests(self):
        check = CHECK["check_manifest"]
        path = "docs/conformance/controls.json"
        good = {
            "source_regression": {
                "test_elapsed_seconds": 12.5,
                "stdout_sha256": SHA,
                "stderr_sha256": SHA,
            }
        }
        self.assertFalse(check(good, path))
        for bad in (
            {"source_regression": {"test_elapsed_seconds": 12.5, "stdout_sha256": SHA}},
            {"source_regression": {"test_elapsed_seconds": 12.5, "stderr_sha256": SHA}},
            {"source_regression": {"test_elapsed_seconds": 12.5, "stdout_sha256": SHA, "stderr_sha256": SHA, "total_tokens": 1}},
            {"live": {"elapsed_seconds": 12.5, "stdout_sha256": SHA, "stderr_sha256": SHA}},
        ):
            with self.subTest(bad=bad):
                self.assertTrue(check(bad, path))

    def test_private_and_broken_links(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            path = root / "docs/example.md"
            path.parent.mkdir()
            for link in ("file:///host/report", "/Users/example/receipt", "/home/me/log",
                         "/private/tmp/run", "file%3A%2F%2Fhost/report", "missing.md"):
                path.write_text(f"[source]({link})\n")
                self.assertTrue(CHECK["check_documents"](root), link)

    def test_qualification_requires_immutable_links_and_distinct_sessions(self):
        path = ROOT / CHECK["QUALIFICATION"]
        report = Path(str(path) + ".md").read_text()
        data = json.loads(Path(str(path) + ".json").read_bytes())
        manifest = json.loads((Path(CHECK["AUTH_DIR"]) / "REPRODUCIBILITY_MANIFEST.json").read_bytes())
        rev = manifest["canonical_public_corpus"]["bundle_commit"]
        check = CHECK["check_qualification"]
        self.assertTrue(check(manifest, data, report.replace(rev, "main", 1)))
        data["profiles"][1]["transcript"] = data["profiles"][0]["transcript"]
        self.assertTrue(check(manifest, data, report))
        data["profiles"].pop()
        self.assertTrue(check(manifest, data, report))


if __name__ == "__main__":
    unittest.main()
