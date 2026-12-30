#!/usr/bin/env python3
"""Offline integrity & public-safety verifier for docs/research/{openresearch-harness,omnigent-companion}."""
import hashlib
import json
import os
import re
import sys

REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
ORX_DIR = os.path.join(REPO_ROOT, "docs", "research", "openresearch-harness")
OMNI_DIR = os.path.join(REPO_ROOT, "docs", "research", "omnigent-companion")

REQUIRED_JSON = [
    os.path.join(ORX_DIR, "qualification.v1.json"),
    os.path.join(OMNI_DIR, "REPRODUCIBILITY_MANIFEST.json"),
    os.path.join(OMNI_DIR, "AI_DISCLOSURE.json"),
]

NO_EM_DASH_FILES = [
    os.path.join(ORX_DIR, "qualification-report.md"),
    os.path.join(ORX_DIR, "qualification.v1.json"),
    os.path.join(OMNI_DIR, "ABSTRACT.md"),
    os.path.join(OMNI_DIR, "REPRODUCIBILITY_MANIFEST.json"),
    os.path.join(OMNI_DIR, "AI_DISCLOSURE.json"),
    os.path.join(OMNI_DIR, "CITATION.cff"),
    os.path.join(OMNI_DIR, "citation.bib"),
    os.path.join(OMNI_DIR, "AUTHOR_REVIEW_PACKAGE.md"),
    os.path.join(OMNI_DIR, "references.bib"),
    os.path.join(OMNI_DIR, "Independent_Governance_Omnigent.tex"),
]

FORBIDDEN_PATTERNS = [
    (r"(?i)propodus", "private Propodus reference"),
    (r"/Users/arx", "local absolute home path"),
    (r"local_01[A-Z0-9]{20,}", "ephemeral local session token"),
    (r"DECAPOD_SESSION_PASSWORD\s*=\s*['\"]?[0-9a-f]{16,}", "ephemeral local session password"),
    (r"BEGIN [A-Z ]*PRIVATE KEY", "private key material"),
]


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    errors = []

    # 1. Validate JSON files
    parsed = {}
    for p in REQUIRED_JSON:
        if not os.path.isfile(p):
            errors.append(f"MISSING JSON: {p}")
            continue
        try:
            with open(p, "r", encoding="utf-8") as f:
                parsed[p] = json.load(f)
        except Exception as exc:
            errors.append(f"INVALID JSON {p}: {exc}")

    # 2. Validate AI_DISCLOSURE.json conforms to alphaXiv MCP schema
    ai_path = os.path.join(OMNI_DIR, "AI_DISCLOSURE.json")
    if ai_path in parsed:
        ad = parsed[ai_path].get("publish_paper_payload_template", {}).get("ai_disclosure", {})
        stages = ad.get("stages", {})
        expected_stages = {"idea", "literature", "experiments", "analysis", "writing"}
        allowed_vals = {"ai", "mixed", "human"}
        if set(stages.keys()) != expected_stages:
            errors.append(f"AI_DISCLOSURE stages mismatch: {sorted(stages.keys())}")
        for k, v in stages.items():
            if v not in allowed_vals:
                errors.append(f"AI_DISCLOSURE invalid stage value {k}={v}")
        tools = ad.get("tools", [])
        if not isinstance(tools, list) or not (1 <= len(tools) <= 10):
            errors.append("AI_DISCLOSURE tools must be a list of 1..10 entries")
        for t in tools:
            if not all(k in t for k in ("model", "harness", "contribution")):
                errors.append(f"AI_DISCLOSURE tool missing required key: {t}")

    # 3. Validate compiled PDF exists, has valid header, and matches manifest SHA-256
    manifest_path = os.path.join(OMNI_DIR, "REPRODUCIBILITY_MANIFEST.json")
    if manifest_path in parsed:
        ma = parsed[manifest_path].get("manuscript_artifacts", {})
        for key_path, key_sha in [
            ("tex_path", "tex_sha256"),
            ("bib_path", "bib_sha256"),
            ("pdf_path", "pdf_sha256"),
        ]:
            rel = ma.get(key_path, "")
            abs_p = os.path.join(REPO_ROOT, rel)
            if not os.path.isfile(abs_p):
                errors.append(f"MISSING manuscript artifact: {rel}")
                continue
            got = sha256_file(abs_p)
            exp = ma.get(key_sha, "")
            if got != exp:
                errors.append(f"SHA256 mismatch for {rel}: got {got}, manifest has {exp}")
            if key_path == "pdf_path":
                with open(abs_p, "rb") as f:
                    hdr = f.read(5)
                if hdr != b"%PDF-":
                    errors.append(f"Invalid PDF header in {rel}: {hdr!r}")

        # Verify all committed Decapod conformance hashes in manifest match repo blobs
        for item in parsed[manifest_path].get("recovered_public_repository_artifacts", []):
            if item.get("repository") == "DecapodLabs/decapod":
                abs_p = os.path.join(REPO_ROOT, item["path"])
                if not os.path.isfile(abs_p):
                    errors.append(f"MISSING Decapod artifact: {item['path']}")
                else:
                    got = sha256_file(abs_p)
                    if got != item["sha256"]:
                        errors.append(
                            f"Decapod artifact SHA256 mismatch for {item['path']}: got {got}, manifest {item['sha256']}"
                        )

    # 4. Enforce zero U+2014 em-dashes and zero forbidden private/secret leaks
    for p in NO_EM_DASH_FILES:
        if not os.path.isfile(p):
            errors.append(f"MISSING text file: {p}")
            continue
        with open(p, "r", encoding="utf-8") as f:
            txt = f.read()
        if "\u2014" in txt:
            errors.append(f"U+2014 em-dash found in {os.path.relpath(p, REPO_ROOT)}")
        for pat, desc in FORBIDDEN_PATTERNS:
            if re.search(pat, txt):
                errors.append(f"Forbidden pattern ({desc}) found in {os.path.relpath(p, REPO_ROOT)}")

    # 5. Confirm canonical corpus URL points to DecapodLabs/research (not alexhraber/OpenResearch)
    cff_path = os.path.join(OMNI_DIR, "CITATION.cff")
    if os.path.isfile(cff_path):
        cff_txt = open(cff_path, "r", encoding="utf-8").read()
        if "https://github.com/DecapodLabs/research" not in cff_txt:
            errors.append("CITATION.cff missing canonical DecapodLabs/research repository URL")

    if errors:
        for e in errors:
            print(f"FAIL: {e}", file=sys.stderr)
        return 1

    print("OK: All OpenResearch (#2856) and Omnigent companion (#2857) artifacts verified.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
