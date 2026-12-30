# Author Review & Pre-Submission Package (`DL-RES-002`)

**Manuscript Title:** *Authority Is Not Intelligence: Architectural Independence in Autonomous Computational Systems*  
**Author:** Alex H. Raber (Decapod Labs)  
**Target Canonical Public Corpus:** `https://github.com/DecapodLabs/research` (`studies/DL-RES-002-authority-is-not-intelligence/`)  
**Status:** `DEPOSITED_PENDING_AUTHOR_REVIEW` (staged in `DecapodLabs/decapod` and canonical `DecapodLabs/research` corpus; NOT yet submitted to alphaXiv or arXiv)

---

## Pre-Submission Author Verification Checklist (Alex H. Raber)

### 1. Authorship, Positioning, and Independence Verification
- [ ] Confirm author line (`Alex H. Raber`), affiliation (`Decapod Labs`), and contact email (`ahr@decapodlabs.ai`).
- [ ] Confirm explicit independence notice remains prominent on Page 1 (mentions of Omnigent, Codex, OpenCode, Antigravity, and GitHub reflect independent engineering observation, not vendor endorsement).
- [ ] Confirm distinct positioning relative to `DL-RES-001` (*Accountable Agentic Engineering: Architectural Foundations of Cognitive Coherence in Autonomous Systems*, Alex H. Raber, Decapod Labs, December 2026; superseding preserved July 2026 archival v1 report *Intent, Custody, Trajectory, and Proof: Toward Accountable Execution in Agentic Software Engineering*, `DecapodLabs/accountable-agentic-execution`): `DL-RES-001` establishes cognitive coherence, governing state `G_t`, spatial intent, and externally mediated metacognition; `DL-RES-002` establishes four-plane architectural independence `(I, X, K, Phi)` and governance invariance under computational substitution.

### 2. Formal Theory, Evidence Partitioning, and Provenance Audit
- [ ] Review Theorems 1 through 4 (Switched Refinement, Safety-Liveness Asymmetry & Verifier-Gap Scaling Bound, Plane-Collapse Necessity, Strict Five-Stratum Adversary Separation), Proposition 1, asynchronous SOS semantics, Five-Stratum Enforcement Ladder (`S0` to `S4`), and formal LTS Counterexamples 1 to 6.
- [ ] Confirm strict separation between Class I routine engineering observations (OpenCode, Antigravity, Codex, Pincher `v0.3.1` -- non-controlled) and Classes II to IV controlled qualifications (`#2693`, `#2703/#2704`, `#2239`, `#2694`, `memoria#212/#182/#172/#170/#138`).
- [ ] Confirm all **UNAVAILABLE / NOT OBSERVED** items remain explicit (`codex exec` dollar cost, `native agy` token/dollar cost, cleaned ephemeral temp checkouts, low-N `N=1` to `N=2` trial counts, `claude` `needs-auth`, unconfigured cloud sandboxes, single local host).
- [ ] Confirm all **OPEN** closure boundaries remain unsoftened:
  - `DecapodLabs/decapod#2694`: Hosted GitHub Ruleset `30477505` refused NC-1..NC-6, yet remains open pending a non-admin worker token (`HTTP 403` on ruleset mutation) and org-immutable or external check producer.
  - `DecapodLabs/memoria#212`: Single-UID OS-ACL + standalone published `v0.3.0` MCP verified, yet remains open pending multi-OS-UID kernel separation and live Omnigent-to-`v0.3.0`-MCP attachment.
  - `DecapodLabs/memoria#182`: Synthetic `>240` B UTF-8 parity verified (`18/18`), yet permissioned real-world held-out benchmark remains open/unexecuted.
  - `DecapodLabs/decapod#2855` (OpenComputer comparative evaluation): Explicitly marked `planned_not_executed`.
- [ ] Confirm Section 8 (*Theoretical Extrapolation to Frontier AI Infrastructure*) remains explicitly demarcated from observed empirical measurements via the Epistemic Boundary Notice.
- [ ] Confirm negative findings and right-censored overhead lower bounds remain prominent (`>= 4.43x` cost, `>= 9.05x` tokens at `96.1%` cached prompt reads, `>= 5.59x` wall-clock time on the 21-line `ledger_calc.py` fixture B2 vs. C; early `memoria 0.1.1` anomalies; upstream Omnigent `0.27.0` driver/version incompatibilities; truncated upstream `agy 1.6.3` 63-hex prefix explicitly marked `verified_sha256: null`).

### 3. Selective Disclosure, Visual Typography, and Public Safety Audit
- [ ] Verify `python3 docs/research/verify_research_packages.py` exits `0` with zero forbidden private internals, zero local `/Users/...` paths, zero credentials, and zero `U+2014` em-dashes.
- [ ] Inspect compiled PDF (`docs/research/authority-independence/Authority_Is_Not_Intelligence.pdf`, 27 pages, 237,879 bytes, 2 original TikZ vector figures, 45 verified references, 0 undefined citations/refs) and confirm exact 64-hex SHA-256 and byte-size parity with `REPRODUCIBILITY_MANIFEST.json` (including all 33 hashed local archive files).
- [ ] Confirm upstream fork `https://github.com/alexhraber/OpenResearch` remains completely untouched (`0` modifications) and separated from canonical corpus `https://github.com/DecapodLabs/research`.

### 4. Post-Approval Actions (Human-Authorized Only)
1. Deposit the approved study package into `https://github.com/DecapodLabs/research` under `studies/DL-RES-002-authority-is-not-intelligence/`.
2. Execute human-authorized preprint submission once deposit commit SHA and release tag are pinned.
3. Never auto-post external replies (e.g., to `omnigent-ai/omnigent#19237` or `openai/codex#65305`) without explicit human authorization.
