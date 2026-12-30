# Author Review Package (`DL-RES-002` / `DecapodLabs/decapod#2857`)

**Manuscript:** *Independent Governance and Knowledge Continuity Across Transient Coding Agents: An Empirical Qualification of Decapod and Memoria on Omnigent*  
**Author:** Alex H. Raber (Decapod Labs)  
**Target Canonical Public Corpus:** `https://github.com/DecapodLabs/research` (`studies/DL-RES-002-omnigent-governance-continuity/`)  
**Target Distribution Route:** `https://www.alphaxiv.org/` (direct web submission or official alphaXiv MCP server `https://api.alphaxiv.org/mcp/v1`)  
**Current Publication State:** `DRAFT_PENDING_AUTHOR_REVIEW` (NOT deposited to `DecapodLabs/research`, NOT submitted to alphaXiv, NOT posted to `omnigent-ai/omnigent#19237`)

---

## Mandatory Pre-Submission Checklist for Alex H. Raber

### 1. Authorship, Affiliation, and Independence Verification
- [ ] Confirm byline (`Alex H. Raber`, `Decapod Labs`, `alexhraber@gmail.com`) and absence of any unapproved co-authors or institutional endorsements.
- [ ] Confirm explicit third-party independence disclaimer: independent evaluation of `omnigent 0.27.0`; not endorsed by or affiliated with Databricks or the Omnigent maintainers.
- [ ] Confirm companion positioning relative to the foundational manuscript (*Intent, Custody, Trajectory, and Proof: Toward Accountable Execution in Agentic Software Engineering*, `DecapodLabs/accountable-agentic-execution`, July 2026).

### 2. alphaXiv Track Selection and `AI_DISCLOSURE.json` Review
- [ ] Review `docs/research/omnigent-companion/AI_DISCLOSURE.json` against alphaXiv's submission policy (`https://www.alphaxiv.org/docs/submission-policy`) and MCP schema (`https://www.alphaxiv.org/docs/mcp`).
- [ ] Decide submission track honestly:
  - **Option A (AI Track via alphaXiv MCP `publish_paper` or web UI):** Appropriate if submitting the manuscript substantially as AI-drafted under human direction; update `ai_disclosure.stages.writing` (`"mixed"` or `"ai"`) to accurately reflect final human editing share.
  - **Option B (Human-Written Track via web UI):** Permitted ONLY after Alex H. Raber performs substantial human authorship/rewriting so the prose is predominantly human-written per alphaXiv policy.
- [ ] Verify every entry in `ai_disclosure.tools` accurately reflects the models and harnesses used during experiments and drafting.
- [ ] Confirm zero claims of peer review or formal venue acceptance anywhere in the manuscript, abstract, metadata, or distribution notes.

### 3. Scientific Rigor and Evidence Audit Sign-Off
- [ ] Review the **Evidence Provenance & Availability Audit Table** in `Independent_Governance_Omnigent.pdf` and `REPRODUCIBILITY_MANIFEST.json`.
- [ ] Confirm all **UNAVAILABLE / NOT OBSERVED** disclosures remain explicit (`codex exec` dollar cost, `native agy` token/dollar cost, cleaned ephemeral `/var/folders/...` trial repos, low-N `N=1` to `N=2` trial counts, `claude` `needs-auth`, unconfigured cloud sandboxes, single-host local runner).
- [ ] Confirm all **OPEN** boundary disclosures remain intact and unsoftened:
  - `DecapodLabs/decapod#2694` remains **OPEN** (hosted GitHub Ruleset `30477505` refused NC-1..NC-6 and delivered PR `#7` / recovered PR `#4`, but all API calls ran under admin account `@alexhraber` and GitHub Free lacks org-immutable workflow enforcement).
  - `DecapodLabs/memoria#212` remains **OPEN** (multi-OS-UID kernel isolation and optional live Omnigent-to-`v0.3.0`-MCP session attachment remain open).
  - `DecapodLabs/memoria#182` remains **OPEN** (permissioned redacted real-world held-out benchmark over notes `>240B` remains unexecuted).
  - `DecapodLabs/decapod#2855` (OpenComputer comparative study) remains `planned_not_executed` with zero empirical claims.
- [ ] Confirm negative results and early 2026-12-23 anomalies remain transparently reported (Profile B2 `4.43x` dollar / `9.05x` token / `5.59x` time overhead vs. Profile C; `adversarial_matrix_v2.json` lexical non-abstention and initial `memoria 0.1.1` concurrent sync discrepancy later resolved in PR `#235`; initial MCP prototype `ambiguous_revise_abstained_safely = false`; `agy` interactive stdin blocking timeouts; Markdown vs. Graph small-corpus overhead and `#170` `T6` turn-1 full-replay win).

### 4. Selective Disclosure and Public Safety Audit
- [ ] Confirm zero private infrastructure internals, zero unreleased private repository names/issues, zero credentials/tokens/session passwords, and zero raw private transcripts appear in the `.tex`, `.pdf`, `.bib`, `.json`, or `.md` files.
- [ ] Confirm `alexhraber/OpenResearch` remains an untouched upstream fork cleanly separated from `DecapodLabs/research`.
- [ ] Confirm nothing has been auto-posted to `omnigent-ai/omnigent#19237` or any external forum without explicit operator action.

### 5. Canonical Corpus Deposit and Distribution Execution (After Sign-Off)
- [ ] Deposit sanitized study bundle into `https://github.com/DecapodLabs/research` at `studies/DL-RES-002-omnigent-governance-continuity/` (including `.tex`, `.bib`, compiled `.pdf`, `ABSTRACT.md`, `REPRODUCIBILITY_MANIFEST.json`, `AI_DISCLOSURE.json`, `CITATION.cff`, `citation.bib`, and `AUTHOR_REVIEW_PACKAGE.md`).
- [ ] Record the exact `DecapodLabs/research` commit SHA and compiled PDF SHA-256 in the publication receipt.
- [ ] Execute authorized alphaXiv upload (`get_upload_instructions` + `publish_paper` on AI Track, or manual web upload) and record the actual returned alphaXiv paper URL, submission status (`published` / `in_review` / `rejected`), and timestamp without claiming peer review.
