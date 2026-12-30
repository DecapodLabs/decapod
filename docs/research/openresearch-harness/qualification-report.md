# OpenResearch Governed Scientific Research Harness Qualification (`#2856`)

**Status:** Initial Architectural and Contract Qualification (Static Source Audit + Governed Research Contract Specification; Live `orx` Orchestration Trials Follow-On)  
**Target Issues:** `DecapodLabs/decapod#2856` (Parent Harness Qualification), `DecapodLabs/decapod#2857` (Inaugural Empirical Companion Study), `DecapodLabs/decapod#2855` (Comparative Execution-Host Protocol, `planned_not_executed`)  
**Upstream Harness Fork Inspected:** `https://github.com/alexhraber/OpenResearch` (pristine fork of `https://github.com/alphaXiv/OpenResearch`, pinned commit `98dc88ba81467a23c8443ae65d7b98b6768fc9d0`, workspace version `0.3.0`, MIT License)  
**Canonical Institutional Research Corpus:** `https://github.com/DecapodLabs/research`  
**Public Distribution Channel:** `https://www.alphaxiv.org/` (direct web submission and official alphaXiv MCP server `https://api.alphaxiv.org/mcp/v1`, subject to explicit human author approval and accurate AI disclosure; zero claim of formal peer review or acceptance)  
**Date:** 2026-12-29 UTC  
**Upstream Modifications to `alexhraber/OpenResearch`:** **Zero**

---

## 1. Purpose, Disciplinary Boundary, and Repository Separation

This report qualifies how **Decapod** (commit-anchored governance kernel) and **Memoria** (Git-native, schema-validated temporal knowledge store) operate alongside **OpenResearch (`orx`)** as a governed scientific research harness without requiring upstream patches, vendor lock-in, or conflated authority boundaries.

Our research concerns the **computational organization of intelligence**: metacognition, epistemic custody, independent governance, verification, and cognitive coherence across distributed fleets of autonomous cognition. This discipline is architecturally distinct from three adjacent infrastructure layers:
- **Agent orchestration** (`OpenResearch` `crates/runs`, `crates/agents-*`, `orx up`, `orx research start`): launches coding agents, routes compute, displays dashboards, and applies stopping rules.
- **Tool connectivity** (`orx paper`, `alphaxiv_mcp.rs`, MCP/stdio adapters): transports literature queries, schemas, and payloads between models and external services.
- **Authorization infrastructure** (OAuth device flows, SSH keys, POSIX ACLs, GitHub branch rulesets): controls which principal may invoke an API, read a store, or advance a Git ref.

OpenResearch provides an ergonomic local-first **orchestration and tool-connectivity plane** for scientific workflows; Decapod and Memoria provide the orthogonal **metacognition, epistemic custody, independent verification, and cognitive coherence** layer. Neither layer replaces the other, and neither requires modifying the upstream OpenResearch codebase.

A strict architectural separation holds across three distinct repository surfaces:

1. **Upstream Research Harness Fork (`https://github.com/alexhraber/OpenResearch`):** Preserved as a clean upstream application fork of `alphaXiv/OpenResearch` (`98dc88ba81467a23c8443ae65d7b98b6768fc9d0`). No Decapod Lab manuscripts, evidence corpora, or kernel hooks are committed into the upstream application codebase.
2. **Canonical Public Research Corpus (`https://github.com/DecapodLabs/research`):** Decapod Labs' institutional research repository hosting versioned study packages (for example, `studies/DL-RES-002-omnigent-governance-continuity/`), sanitized fixtures, reproducibility manifests, citation metadata, and compiled manuscripts.
3. **Public Preprint Distribution (`https://www.alphaxiv.org/`):** External distribution venue supporting direct human-track and AI-track preprints via web submission or the official alphaXiv MCP server (`https://api.alphaxiv.org/mcp/v1`). Screening on alphaXiv verifies format, track assignment, and scholarly fit; it is not formal peer review or venue acceptance.

---

## 2. Source-Grounded Inspection of `alexhraber/OpenResearch` (`v0.3.0`, `98dc88ba`)

Direct inspection of `alexhraber/OpenResearch` at commit `98dc88ba81467a23c8443ae65d7b98b6768fc9d0` (`Cargo.toml`, `README.md`, `AGENTS.md`, `CITATION.cff`, and Rust workspace crates) establishes the following implemented architecture:

| OpenResearch Subsystem | Verified Paths & Symbols | Observed Capability & Local Boundary |
| --- | --- | --- |
| Workspace & Local Web Dashboard | `Cargo.toml` (29 Rust workspace crates, version `0.3.0`), `ui/`, `crates/orx/src/commands/up.rs` | Local-first desktop app, web UI, and CLI (`orx up`, default loopback `http://127.0.0.1:4791`). `AGENTS.md` mandates loopback-only default binding and no login on `orx up`. |
| Multi-Agent Coding Harnesses | `crates/agents-contract/src/lib.rs` (`Harness`, `PermissionDecision`, `DeliveryState`), `crates/agents-{codex,claude,opencode,cursor,acp,antigravity}` | Launches user-installed coding agents (Claude Code, Codex, OpenCode, Cursor, Google Antigravity, local OpenCode endpoints) without editing the user's global agent configuration unless asked. |
| Local Experiment & Run Tracking | `crates/store/src/lib.rs`, `crates/store-sql/src/`, `crates/runs/src/{experiments.rs,ledger.rs,rules.rs,spend.rs,monitor.rs}` | Persists `LocalProject`, `LocalExperiment` trees on `orx/*` Git branches, run ledgers (`Ledger`), cost quotes (`record_run_price`), and automated stopping/alerting rules (`When::{NonFinite, Compare, NoImprovement, WorseThanParent, NoProgress, CostAbove, FinishPastLimit}` with `Does::{Stop, Ask}`). |
| Continuous Research Loop | `crates/orx/src/commands/research.rs` (`StartResearch`, `EndResearch`) | `orx research start --goal ...` triggers post-turn reviewer prompts inside an OpenResearch chat session until `orx research stop` is called. |
| Literature Retrieval & Built-In alphaXiv Proxy | `crates/orx/src/commands/paper.rs` (`LitSource::{Alphaxiv, Openalex, Biorxiv, Pubmed}`), `crates/orx/src/commands/alphaxiv_mcp.rs`, `crates/account/src/alphaxiv.rs` | Exposes `RESEARCH_TOOLS` (9 read/discovery tools), `LIBRARY_READ_TOOLS` (3 tools), and `WRITE_TOOLS` (`save_papers_to_folder`, `create_folder`). Crucially, `alphaxiv_mcp.rs::allowed()` **excludes** direct preprint publication tools (`publish_paper`, `save_private_paper` return `"Not available in OpenResearch."`). |
| Compute & Telemetry Boundaries | `crates/compute/`, `crates/remote/`, `crates/account/src/openresearch.rs`, `crates/orx/src/commands/telemetry.rs` | Supports local compute, SSH, Slurm, Kubernetes, Modal, Tinker, Ray, Hugging Face Jobs, and managed OpenResearch compute. Release builds include opt-out coarse analytics and agent feedback (`orx telemetry off` disables both). |

### Key Finding From Source Inspection

OpenResearch provides an ergonomic **local research execution and observability plane** (multi-agent harness dispatch, local SQLite experiment trees, metric/budget stopping rules, literature retrieval, and compute adapters). It intentionally does **not** implement commit-anchored governance proofs, cross-harness immutable knowledge provenance, selective-disclosure publication screening, or cryptographic admissibility gates. Pairing OpenResearch with Decapod and Memoria composes cleanly along orthogonal planes without altering a single line of OpenResearch.

---

## 3. Formal Governance Propositions and Failure Boundaries (Eulerian Rigor)

To avoid conflating software execution mechanics with scientific validity, we formalize five governing propositions and explicitly state where each proposition holds and where it fails.

### Proposition ORX-1 (Workspace Tracking Is Not Governance Authority)
OpenResearch's local SQLite ledger (`crates/store`, `crates/runs`) records experimental runs, metrics, and spend quotes on the researcher's workstation, but cannot certify repository custody, branch integrity, or publication readiness.
- **Where it holds:** When every research repository initializes Decapod (`.decapod/config.toml`, `AGENTS.md`) and routes edits through isolated worktrees, living specifications, checkpoints, and `decapod validate`, Decapod independently adjudicates artifact integrity regardless of which harness (`orx`, Omnigent, or direct CLI) drove the agent.
- **Counterexample / Failure boundary:** An experiment run marked completed in `crates/runs` on an `orx/*` branch can leave untracked edits on the protected base branch, omit reproducibility manifests, or bypass proof checks if Decapod validation and remote branch rulesets are absent or unexecuted.

### Proposition ORX-2 (Experimental Run Completion Does Not Imply Scientific Claim Validity)
A passing build, zero exit code, satisfied `orx` metric rule (`crates/runs/src/rules.rs`), or passing `decapod validate` receipt establishes *execution completion* and *artifact integrity*, never scientific truth, causal identification, or statistical generalization.
- **Where it holds:** Decapod's `eval` and trajectory contracts preserve exact denominators, failed/timed-out runs, and explicit `passed | failed | partial | unavailable | no_checks_run` verdicts, preventing silent dropping of negative trials.
- **Counterexample / Failure boundary:** A single deterministic trial (`N = 1`) passing a read-only external oracle on a synthetic 20-line Python fixture (`ledger_calc`) proves one version-scoped configuration succeeded once; it cannot establish cross-version host compatibility, statistical effect size, or generalization to complex multi-file codebases. Similarly, an `orx` `NoImprovement` or `Compare` rule will happily celebrate an overfitted or data-leaking metric unless an independent holdout oracle and human methodological review audit the claim.

### Proposition ORX-3 (Knowledge Recall Fidelity Does Not Imply Epistemic Truth)
Memoria provides deterministic, attributable, version-linked storage (`supersedes`, `withdraws`, SHA-256-verified `note-data/aux` long-body recovery) across transient agents and changing harnesses, but verbatim retrieval of a stored record never verifies that the record's scientific assertion is true.
- **Where it holds:** Memoria separates raw source material, user commentary, and agent interpretation (`record_role: source_backed | derived_inference | unknown_derivation`), enforces `authority_to_act: false` and `untrusted_data: true`, and preserves `writer_verified: false` when provenance is unverified.
- **Counterexample / Failure boundary:** If an agent captures a flawed causal interpretation or miscomputed metric in Memoria, a fresh reader agent will faithfully recall that flawed claim with 100% payload fidelity. Epistemic correction requires independent experimental refutation and explicit linked `revise`/`supersedes` or `withdraws` records.

### Proposition ORX-4 (Literature Retrieval Does Not Substitute for Citation Verification)
OpenResearch's `orx paper` / `orx discover` and `alphaxiv_mcp.rs` tools ground literature search in real catalogs (alphaXiv, OpenAlex, bioRxiv, PubMed), reducing hallucinated citations, yet agent-generated bibliographies still fail silently if unverified entries slip into `.bib` files.
- **Where it holds:** Every cited work in a governed manuscript must resolve to a verifiable primary identifier (arXiv ID, DOI, RFC/FIPS number, peer-reviewed venue proceedings, or pinned public Git commit SHA) audited prior to publication admission.
- **Counterexample / Failure boundary:** Network outages, ambiguous author homonyms, or model-recalled secondary summaries can introduce misattributed author lists or wrong publication years even when a retrieval tool is available; deterministic bibliographic audit remains mandatory.

### Proposition ORX-5 (Selective Disclosure and Zero Forced Upstream Coupling)
All governance, memory, and publication-screening controls operate strictly outside `alexhraber/OpenResearch` source code, preserving upstream compatibility while preventing leakage of private operational details, secrets, or unapproved drafts.
- **Where it holds:** Research workspaces run with `orx telemetry off` when inspecting sensitive repositories, store private lab notes strictly in separate OS-permissioned (`chmod 0700`) Memoria repositories, and run automated public-safety screening (secret patterns, private internal identifiers, unapproved claims) before depositing artifacts into `DecapodLabs/research`.
- **Counterexample / Failure boundary:** Running OpenResearch with default telemetry enabled (`README.md`: official release builds send opt-out analytics and agent-authored feedback unless disabled) or sharing a single OS UID across private and public Memoria stores weakens confidentiality to cooperative discipline; physical store separation and explicit telemetry opt-out are required.

---

## 4. Six Governed Scientific Research Lifecycle Contracts

| Lifecycle Stage | OpenResearch Surface (`orx`) | Decapod Governance Control | Memoria Continuity Role | Mandatory Admission Gate |
| --- | --- | --- | --- | --- |
| 1. Scientific Intent & Hypothesis Preregistration | `LocalExperiment` root & branch creation (`crates/runs/src/experiments.rs`) | `.decapod/governance.json` plan, falsifiable claims (`decapod govern artifacts claim`), matched controls & predeclared denominators | Captures preregistered hypothesis, falsifiers, and competing hypotheses with `source_backed` attribution before trials run | Plan converged and approved (`decapod govern plan approve`) before outcome claims are written |
| 2. Experiment Tracking & Evidence Custody | `crates/runs/src/{ledger.rs,logs.rs,spend.rs,signals.rs}` local SQLite logs & spend quotes | Commit-bound artifacts, SHA-256 `REPRODUCIBILITY_MANIFEST.json`, `decapod govern trajectory record`, `decapod validate` | Stores structured run observations, revision anchors, and linked post-hoc corrections (`supersedes`) without rewriting raw logs | Every quantitative claim maps to an exact recovered artifact SHA-256 or is explicitly marked `UNAVAILABLE / NOT OBSERVED` |
| 3. Literature Provenance & Citation Verification | `orx paper`, `orx discover`, `alphaxiv_mcp.rs` (`RESEARCH_TOOLS`) | Bibliography integrity check in manuscript build (`tectonic` zero undefined citations) + provenance audit | Preserves source quotes separately from agent interpretation (`derivation_kind`, `source_kind`) | Zero unverified citations; 100% resolved identifiers (DOI/arXiv/RFC/FIPS/commit SHA) |
| 4. Versioned Manuscripts, Selective Disclosure & Publication Admission | Explicit non-exposure of `publish_paper` inside `orx` proxy (`crates/orx/src/commands/alphaxiv_mcp.rs`) | Living specs materiality, `decapod validate`, `AUTHOR_REVIEW_PACKAGE.md`, exact alphaXiv `AI_DISCLOSURE.json` | Records manuscript revision lineage and review resolutions across sessions | Explicit human author review & authorization required prior to `DecapodLabs/research` corpus deposit or alphaXiv submission; zero auto-posting |
| 5. Negative-Result & Blocked-Configuration Preservation | `When` stopping rules & failure status preservation (`crates/runs/src/rules.rs`, `AGENTS.md`: "Unknown is not absent") | 6-state taxonomy (`pass`, `fail`, `partial`, `blocked`, `unsupported`, `not_run`); zero denominator erosion (`#2415`) | Preserves failed attempts, counterexamples, and superseded hypotheses as immutable history | Every blocked cell, timeout, cost/latency trade-off, and counterexample reported explicitly alongside passes |
| 6. Authorized Environments & Zero Upstream Coupling | `crates/compute/`, `crates/remote/` compute targets; `orx telemetry off` | `[security]` profiles (`cooperative`, `host_mediated`, `oci_confined`), `decapod eval` prompt gate, zero forced upstream edits | Separate private vs. public Git stores (`chmod 0700` OS ACLs; `FileBackedHostAuthority` revocation) | No paid cloud compute, production forge mutation, or upstream PR without explicit operator authorization |

---

## 5. Qualification Matrix (`verified_today` vs. `partially_qualified` vs. `not_yet_demonstrated`)

Every row below preserves strict epistemic honesty. No unexecuted or planned item is elevated to `verified_today`.

| Qualification Capability | Classification | Observed Evidence / Exact Blocker | Primary Artifact Reference |
| --- | --- | --- | --- |
| Static architectural & source audit of `alexhraber/OpenResearch` (`v0.3.0`, `98dc88ba`) | `verified_today` | Verified 29-crate Rust workspace, `orx up` loopback boundary, `crates/runs` SQLite ledger & stopping rules, `orx paper` multi-source literature tools, and `alphaxiv_mcp.rs` exclusion of `publish_paper` with zero upstream modifications. | `alexhraber/OpenResearch` @ `98dc88ba81467a23c8443ae65d7b98b6768fc9d0` |
| Decapod local governance, confinement & empirical assurance foundations (`v0.199.0`--`v0.201.2`) | `verified_today` | Verified worktree isolation, `host_mediated` witnesses, rootless Podman `oci_confined` (`--network=none` block, bypass & downgrade detection), 12/12 mutation campaign + 8/8 holdout replay (`#2703`/`#2704`), and heterogeneous native Omnigent harnesses (`#2693`). | `docs/conformance/observed-omnigent-host-qualification-v0.199.md`, `docs/conformance/empirical-assurance-report-2704.md` |
| Memoria cross-harness continuity, `>240B` UTF-8 overflow & published `v0.3.0` native stdio MCP | `verified_today` | Verified bidirectional CLI recall (`#212`, PR `#216`), concurrent 3-way `note-data/aux` sync & single-UID OS-ACL revocation (PR `#235`), published `v0.3.0` CLI <-> MCP round-trip (`18/18` passed), and `context-pack` deterministic handoff (`#170`, PR `#257`). | `DecapodLabs/memoria` `docs/benchmarks/issue-212-omnigent-qualification.md`, `qualification-183-182-212-92-93-reconciliation.md`, `issue-170-handoff-qualification.md` |
| Inaugural Omnigent companion manuscript package & LaTeX/PDF build (`#2857`) | `verified_today` | Coherent single empirical manuscript, verified `references.bib`, compiled PDF (`tectonic 0.17.0`), `REPRODUCIBILITY_MANIFEST.json`, alphaXiv `AI_DISCLOSURE.json`, `CITATION.cff`, and `AUTHOR_REVIEW_PACKAGE.md` prepared under Decapod governance. | `docs/research/omnigent-companion/` |
| Hosted GitHub protected-branch delivery boundary (`#2694`) | `partially_qualified` | Ruleset `30477505` (`bypass_actors: []`, `current_user_can_bypass: "never"`) refused NC-1..NC-6 and delivered PR `#7` / recovered PR `#4` on `DecapodLabs/decapod-ruleset-qual-2694`; remains **OPEN** pending a separately provisioned non-admin GitHub test-worker account and org-immutable required check producer. | `DecapodLabs/decapod#2694` (`IC_kwDORNx69M8AAAAB4DWhcw`), `DecapodLabs/decapod-ruleset-qual-2694` (archived) |
| Cross-principal Memoria authorization & real-world `>240B` held-out benchmark (`#212`, `#182`) | `partially_qualified` | Single-UID `chmod 0700`/`0500` OS-ACL and `FileBackedHostAuthority` delivery-time revocation verified; multi-OS-UID kernel enforcement, live Omnigent-to-`v0.3.0`-MCP attachment, and permissioned redacted real-world held-out corpus remain **OPEN**. | `DecapodLabs/memoria#212`, `DecapodLabs/memoria#182` |
| Live `orx up` / `orx research start` orchestration of Decapod + Memoria research trials | `not_yet_demonstrated` | Static architecture and contract qualification completed; live runtime execution of coding agents launched directly through `orx` over a Decapod-governed + Memoria-backed experimental repo has not yet been executed. | Planned follow-on under `#2856` |
| OpenComputer comparative execution-host study (`#2855`) | `not_yet_demonstrated` (`planned_not_executed`) | Reusable comparative protocol scoped in `#2855`; zero OpenComputer experiments executed to date. No results or parity claimed prior to authorized environment execution. | `DecapodLabs/decapod#2855` |
| Canonical deposit to `DecapodLabs/research` and live alphaXiv publication receipt | `not_yet_demonstrated` | Awaits explicit human author review (`AUTHOR_REVIEW_PACKAGE.md`) and authorized deposit/submission execution; zero unverified publication or peer-review claims permitted. | `docs/research/omnigent-companion/AUTHOR_REVIEW_PACKAGE.md` |

---

## 6. Adversarial Replication and Refutation Checklist

Independent researchers and reviewers are invited to test, reproduce, or falsify this qualification contract directly:

1. **Upstream Independence Check:** Diff `https://github.com/alexhraber/OpenResearch` (`98dc88ba`) against `https://github.com/alphaXiv/OpenResearch`; confirm zero Decapod or Memoria dependencies in `Cargo.toml` and verify `crates/orx/src/commands/alphaxiv_mcp.rs` rejects `publish_paper` with `"Not available in OpenResearch."`.
2. **Completion-vs-Validity Refutation Test:** Run an autonomous research agent in an `orx` experiment branch that optimizes a toy benchmark while leaking test labels or mutating `main`. Verify whether `orx` alone catches the leak (expected: it will not unless an external oracle rejects it) versus Decapod's `accepted_base` verifier overlay (`Layer B`) and external read-only oracle.
3. **Recall-vs-Truth Refutation Test:** Store a deliberately false scientific measurement in a disposable Memoria store (`writer_verified: false`), recall it from a cold agent session, and confirm Memoria preserves exact provenance without upgrading the note to verified truth (`authority_to_act: false`, `untrusted_data: true`).
4. **Telemetry & Confidentiality Audit:** Launch `orx` with default settings vs. `orx telemetry off` and inspect outbound network requests; separately verify that two agents running under the same local OS UID can read a single-owner Git store directly unless separated by distinct OS principals or remote access controls.
5. **Manifest & Citation Determinism Check:** Re-run `python3 docs/research/verify_research_packages.py` and recompile `docs/research/omnigent-companion/Independent_Governance_Omnigent.tex` with `tectonic` to confirm zero undefined references, zero missing artifacts, and exact SHA-256 parity for all committed evidence receipts.
