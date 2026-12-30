#!/usr/bin/env python3
"""Offline integrity & public-safety verifier for docs/research/{openresearch-harness,authority-independence}."""
import hashlib
import json
import os
import re
import sys

REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
ORX_DIR = os.path.join(REPO_ROOT, "docs", "research", "openresearch-harness")
AUTH_DIR = os.path.join(REPO_ROOT, "docs", "research", "authority-independence")
SUPERSEDED_DIR = os.path.join(REPO_ROOT, "docs", "research", "omnigent-companion")

REQUIRED_JSON = [
    os.path.join(ORX_DIR, "qualification.v1.json"),
    os.path.join(AUTH_DIR, "REPRODUCIBILITY_MANIFEST.json"),
]

NO_EM_DASH_FILES = [
    os.path.join(ORX_DIR, "qualification-report.md"),
    os.path.join(ORX_DIR, "qualification.v1.json"),
    os.path.join(AUTH_DIR, "ABSTRACT.md"),
    os.path.join(AUTH_DIR, "REPRODUCIBILITY_MANIFEST.json"),
    os.path.join(AUTH_DIR, "CITATION.cff"),
    os.path.join(AUTH_DIR, "citation.bib"),
    os.path.join(AUTH_DIR, "AUTHOR_REVIEW_PACKAGE.md"),
    os.path.join(AUTH_DIR, "references.bib"),
    os.path.join(AUTH_DIR, "Authority_Is_Not_Intelligence.tex"),
]

FORBIDDEN_PATTERNS = [
    (r"(?i)propodus", "private Propodus reference"),
    (r"/Users/arx", "local absolute home path"),
    (r"local_01[A-Z0-9]{20,}", "ephemeral local session token"),
    (r"DECAPOD_SESSION_PASSWORD\s*=\s*['\"]?[0-9a-f]{16,}", "ephemeral local session password"),
    (r"BEGIN [A-Z ]*PRIVATE KEY", "private key material"),
    (r"(?i)ai_disclosure|ai-disclosure|AI_DISCLOSURE", "forbidden AI disclosure boilerplate"),
    (r"(?i)alexhraber@gmail\.com", "superseded personal email address (must use ahr@decapodlabs.ai)"),
]


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    errors = []

    # 1. Ensure superseded duplicate directory and deprecated AI_DISCLOSURE.json are absent
    if os.path.exists(SUPERSEDED_DIR):
        errors.append(f"SUPERSEDED duplicate directory present: {SUPERSEDED_DIR}")
    for candidate in (
        os.path.join(AUTH_DIR, "AI_DISCLOSURE.json"),
        os.path.join(ORX_DIR, "AI_DISCLOSURE.json"),
    ):
        if os.path.exists(candidate):
            errors.append(f"FORBIDDEN artifact present: {candidate}")

    # 2. Validate JSON files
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

    # 3. Validate compiled PDF exists, has valid header, and matches manifest SHA-256
    manifest_path = os.path.join(AUTH_DIR, "REPRODUCIBILITY_MANIFEST.json")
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

    # 4. Enforce zero U+2014 em-dashes and zero forbidden private/secret/disclosure patterns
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

    # 5. Confirm canonical corpus URL and institutional research email (ahr@decapodlabs.ai)
    cff_path = os.path.join(AUTH_DIR, "CITATION.cff")
    if os.path.isfile(cff_path):
        cff_txt = open(cff_path, "r", encoding="utf-8").read()
        if "https://github.com/DecapodLabs/research" not in cff_txt:
            errors.append("CITATION.cff missing canonical DecapodLabs/research repository URL")
        if "studies/DL-RES-002-authority-is-not-intelligence" not in cff_txt:
            errors.append("CITATION.cff missing canonical DL-RES-002-authority-is-not-intelligence study path")
    for req_email_file in (
        os.path.join(AUTH_DIR, "Authority_Is_Not_Intelligence.tex"),
        os.path.join(AUTH_DIR, "CITATION.cff"),
        os.path.join(AUTH_DIR, "AUTHOR_REVIEW_PACKAGE.md"),
    ):
        if os.path.isfile(req_email_file):
            txt = open(req_email_file, "r", encoding="utf-8").read()
            if "ahr@decapodlabs.ai" not in txt:
                errors.append(
                    f"Missing required institutional research email ahr@decapodlabs.ai in {os.path.relpath(req_email_file, REPO_ROOT)}"
                )

    if errors:
        for e in errors:
            print(f"FAIL: {e}", file=sys.stderr)
        return 1

    print("OK: All OpenResearch (#2856) and Authority Is Not Intelligence (#2857, DL-RES-002) artifacts verified.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
