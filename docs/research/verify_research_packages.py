#!/usr/bin/env python3
"""Offline integrity checks for the public documentation and research corpus."""
import hashlib
import json
import os
import re
import sys
from pathlib import Path
from urllib.parse import unquote

REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
ORX_DIR = os.path.join(REPO_ROOT, "docs", "research", "openresearch-harness")
AUTH_DIR = os.path.join(REPO_ROOT, "docs", "research", "authority-independence")
SUPERSEDED_DIR = os.path.join(REPO_ROOT, "docs", "research", "omnigent-companion")
QUALIFICATION = "docs/conformance/observed-omnigent-host-qualification-v0.199"
STUDY = "studies/DL-RES-002-authority-is-not-intelligence"
BUNDLE = f"{STUDY}/reproduction/omnigent-v0.199.0"

REQUIRED_JSON = [
    os.path.join(ORX_DIR, "qualification.v1.json"),
    os.path.join(AUTH_DIR, "REPRODUCIBILITY_MANIFEST.json"),
    os.path.join(REPO_ROOT, QUALIFICATION + ".json"),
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
    (r"local_01[A-Z0-9]{20,}", "ephemeral local session token"),
    (r"DECAPOD_SESSION_PASSWORD\s*=\s*['\"]?[0-9a-f]{16,}", "ephemeral local session password"),
    (r"BEGIN [A-Z ]*PRIVATE KEY", "private key material"),
    (r"(?i)ai_disclosure|ai-disclosure|AI_DISCLOSURE", "forbidden AI disclosure boilerplate"),
    (r"(?i)alexhraber@gmail\.com", "superseded personal email address (must use ahr@decapodlabs.ai)"),
]

SHA_FIELD = re.compile(r"sha[-_]?256", re.I)
TRANSCRIPT = re.compile(r"\.(?:jsonl|log)$", re.I)
METRIC = re.compile(r"(?:^|_)(?:tokens?|cost|duration|elapsed|wall)(?:_|$)", re.I)
LOCAL = re.compile(r"file://|/(?:Users|home|private/tmp)/|[a-z]:[\\/]+Users[\\/]|"
                   r"\]\((?:/tmp/|~/)|~/src/", re.I)


def digest(value):
    """Reject repeated fill patterns as well as shortened and prefixed hashes."""
    return (isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value) is not None
            and not re.fullmatch(r"(.{1,32})\1+", value))


def unique_keys(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key {key}")
        result[key] = value
    return result


def check_manifest(data, path):
    """Each session row binds its own raw bytes, never a sibling or a summary."""
    errors = []
    schema = data.get("schema_version") if isinstance(data, dict) else None
    pilot = schema in ("decapod.outcome-observations.v1", "decapod.outcome-comparison.v1")
    # The assurance campaign measures subprocess wall times, without session logs.
    clocks = schema in ("decapod.empirical-assurance-report.v1",
                        "decapod.empirical-assurance-holdout-replay.v1")
    qualification = path.startswith("docs/conformance/") or "qualification" in path

    def walk(obj, loc, bound=False):
        if isinstance(obj, list):
            for i, item in enumerate(obj):
                walk(item, f"{loc}[{i}]")
            return
        if isinstance(obj, str) and LOCAL.search(unquote(obj)):
            errors.append(f"{loc} contains a workstation reference")
        if not isinstance(obj, dict):
            return
        raw = obj.get("transcript")
        if isinstance(raw, dict):
            bound = (isinstance(raw.get("path"), str) and TRANSCRIPT.search(raw["path"])
                     and digest(raw.get("sha256")))
            if not bound:
                errors.append(f"{loc}.transcript needs a raw .jsonl or .log path and SHA-256")
        for key, value in obj.items():
            field = f"{loc}.{key}"
            if pilot and key == "identity_missing" and isinstance(value, dict):
                # This protocol indexes absence reasons by the names of null fields.
                for name, reason in value.items():
                    if name not in obj or obj[name] is not None or reason not in (
                            "not_applicable", "not_observed"):
                        errors.append(f"{field}.{name} needs a null field and a known reason")
                continue
            if SHA_FIELD.search(key) and value is not None and not digest(value):
                errors.append(f"{field} must be a lowercase, non-placeholder SHA-256")
            if TRANSCRIPT.search(key) and not digest(value):
                errors.append(f"{field} needs a direct transcript digest")
            if isinstance(value, str) and TRANSCRIPT.search(value):
                if not digest(obj.get("sha256" if key == "path" else key + "_sha256")):
                    errors.append(f"{field} lacks a direct transcript digest")
            source_regression_clock = (
                loc.endswith(".source_regression")
                and key == "test_elapsed_seconds"
                and digest(obj.get("stdout_sha256"))
                and digest(obj.get("stderr_sha256"))
            )
            if (qualification and value is not None and METRIC.search(key)
                    and not (clocks and key in ("elapsed_ms", "total_elapsed_ms"))
                    and not source_regression_clock
                    and not bound):
                errors.append(f"{field} requires a transcript with path and sha256 on this run")
            walk(value, field, bound if key in ("metrics", "usage") else False)

    walk(data, path)
    return errors


def check_documents(root):
    errors = []
    documents = list(root.glob("*.md"))
    specs = root / ".decapod/managed/specs"
    documents.extend(specs.glob("*.md"))
    for folder in ("docs", "bindings", "packages", "assets", "src", "tests", ".github"):
        documents.extend((root / folder).rglob("*" if folder == "docs" else "*.md"))
    for p in sorted(documents):
        if "node_modules" in p.parts or (root / "docs/book/book") in p.parents:
            continue
        if not p.is_file() or p.suffix.lower() not in {
                ".md", ".mdx", ".txt", ".rst", ".json", ".bib", ".tex", ".cff", ".html"}:
            continue
        rel = p.relative_to(root).as_posix()
        for n, line in enumerate(p.read_text(encoding="utf-8").splitlines(), 1):
            if LOCAL.search(unquote(line)):
                errors.append(f"{rel}:{n} contains a workstation reference")
            if p.parent == specs:
                continue
            if p.suffix in (".md", ".mdx") or rel == "docs/agent/llms.txt":
                for link in re.findall(r"\]\(([^ )]+)", line):
                    target = unquote(link.split("#")[0])
                    if not target or "://" in target or target.startswith("mailto:"):
                        continue
                    # The embedded llms index deliberately uses repository-relative paths.
                    base = root if rel == "docs/agent/llms.txt" else p.parent
                    resolved = (base / target).resolve()
                    if root not in resolved.parents or not resolved.exists():
                        errors.append(f"{rel}:{n} broken local link {link}")
                if rel.startswith(("docs/research/", "docs/conformance/")):
                    for token in re.findall(r"\b[a-fA-F0-9]{41,}\b", line):
                        if not digest(token):
                            errors.append(f"{rel}:{n} malformed digest")
    return errors


def check_qualification(manifest, record, report):
    errors = []
    corpus = manifest["canonical_public_corpus"]
    rev = corpus["bundle_commit"]
    raw = f"https://raw.githubusercontent.com/DecapodLabs/research/{rev}/{BUNDLE}"
    guide = f"https://github.com/DecapodLabs/research/blob/{rev}/{BUNDLE}/README.md"
    if (not re.fullmatch("[0-9a-f]{40}", rev)
            or not digest(corpus.get("bundle_manifest_sha256"))
            or corpus.get("bundle_manifest_url") != f"{raw}/manifest.json"
            or record.get("bundle_manifest") != corpus["bundle_manifest_url"]):
        errors.append("DL-RES-002 needs one immutable bundle and manifest digest")
    for ref in re.findall(r"DecapodLabs/research/(?:blob/|tree/)?([^/]+)/studies/", report):
        if ref != rev:
            errors.append("Unexpected research revision in qualification report")
    paths = ["fixtures/make_decapod_fixture.sh", "oracles/decapod_oracle.py",
             "runs/decapod/matched_results.json", "runs/decapod/omnigent_opencode2032_free_result.json",
             "runs/decapod/oci_sandbox_qualification.json", "runs/decapod/host_mediated_clean.json",
             "runs/decapod/protected_branch_publication.json", "runs/decapod/minimal_results.json",
             "manifest.json", "replay.py", "SHA256SUMS"]
    for url in [guide] + [f"{raw}/{name}" for name in paths]:
        if f"]({url})" not in report:
            errors.append(f"Missing pinned Omnigent link {url}")
    rows = record["profiles"]
    if (sorted(row["profile"] for row in rows) != ["A", "B1", "B2", "B3", "C", "D"]
            or len({row["transcript"]["sha256"] for row in rows}) != 6
            or len({row["transcript"]["path"] for row in rows}) != 6
            or any(row["transcript"]["bytes"] <= 0 or row["summary"] not in paths
                   or row["elapsed_s"] <= 0 for row in rows)):
        errors.append("Expected six distinct Omnigent profile transcripts and timing records")
    indexed = {item["path"] for item in manifest["recovered_public_repository_artifacts"]
               if item["repository"] == "DecapodLabs/decapod"}
    if not {QUALIFICATION + ".md", QUALIFICATION + ".json"} <= indexed:
        errors.append("DL-RES-002 must bind both Omnigent report and profile inventory")
    return errors


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> int:
    root = Path(REPO_ROOT)
    errors = check_documents(root)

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
    paths = {str(p) for folder in ("conformance", "research")
             for p in (root / "docs" / folder).rglob("*.json")}
    for p in sorted(paths.union(REQUIRED_JSON)):
        if not os.path.isfile(p):
            errors.append(f"MISSING JSON: {p}")
            continue
        try:
            with open(p, "r", encoding="utf-8") as f:
                parsed[p] = json.load(f, object_pairs_hook=unique_keys)
                errors.extend(check_manifest(parsed[p], Path(p).relative_to(root).as_posix()))
        except Exception as exc:
            errors.append(f"INVALID JSON {p}: {exc}")

    # 3. Validate compiled PDF exists, has valid header, and matches manifest SHA-256
    manifest_path = os.path.join(AUTH_DIR, "REPRODUCIBILITY_MANIFEST.json")
    record_path = os.path.join(REPO_ROOT, QUALIFICATION + ".json")
    if manifest_path in parsed and record_path in parsed:
        try:
            report = (root / (QUALIFICATION + ".md")).read_text(encoding="utf-8")
            errors.extend(check_qualification(parsed[manifest_path], parsed[record_path], report))
        except (KeyError, TypeError, OSError) as exc:
            errors.append(f"Invalid Omnigent qualification evidence: {exc}")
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
        cff_txt = Path(cff_path).read_text(encoding="utf-8")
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
            txt = Path(req_email_file).read_text(encoding="utf-8")
            if "ahr@decapodlabs.ai" not in txt:
                errors.append(
                    f"Missing required institutional research email ahr@decapodlabs.ai in {os.path.relpath(req_email_file, REPO_ROOT)}"
                )

    if errors:
        for e in errors:
            print(f"FAIL: {e}", file=sys.stderr)
        return 1

    print(f"OK: {len(paths)} JSON files, documentation links, manuscript hashes and "
          "Omnigent transcript bindings verified offline.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
