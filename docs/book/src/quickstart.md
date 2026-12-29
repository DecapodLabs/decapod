# Quickstart

**Humans do not interface with Decapod. Decapod is an agent interface** - an industrial-grade governance kernel and control-plane driver operated autonomously by coding agents.

**Agent governance is about judgment.** Decapod gives your coding agent sensible defaults so it works within your project's intent, constraints, and evidence requirements. Install Decapod once with Homebrew, tell your coding agent `"use decapod in this repo"`, and keep prompting with your chosen agent, harness, and model. You state desired outcomes and review committed results in Git, pull requests, living specs, `.decapod/governance.json`, or [Darkmatter](https://decapodlabs.ai/darkmatter/).

> **Who runs what:** A **human operator** installs the binary once, prompts their coding agent in plain English, and reviews committed evidence. Humans never run Decapod subcommands on the CLI. **Your coding agent** inspects the repository, initializes or resumes `.decapod/` while preserving existing project rules, and drives the kernel autonomously at decision, workspace, and validation boundaries.

---

<div aria-hidden="true"><span id="1-installation-human"></span></div>

## 1. Install the binary (Human)

Install Decapod with **Homebrew** (recommended):

```sh
brew install decapodlabs/tap/decapod
```

Homebrew installs prebuilt native binaries for Apple Silicon and Intel macOS as well as ARM64 and x86-64 Linux via [`DecapodLabs/homebrew-tap`](https://github.com/DecapodLabs/homebrew-tap), with no Rust toolchain required. Upgrade later with `brew upgrade decapodlabs/tap/decapod`.

### Alternative installation methods

If you prefer Cargo, Nix, or the optional Darkmatter human workspace:

```bash
# Cargo prebuilt binary (requires Rust/Cargo + cargo-binstall):
cargo binstall decapod

# Or compile directly from crates.io with locked dependencies:
cargo install decapod --locked

# Or install with Nix flakes:
nix profile install github:DecapodLabs/decapod

# Optional human inspection & team workspace (Darkmatter):
brew install decapodlabs/tap/darkmatter && darkmatter
```

**Local SQLite prerequisite:** Legacy local SQLite repositories use a host SQLite shared library via Dactyl. If your agent reports `LOCAL_SQLITE_RUNTIME_REQUIRED`, install your OS SQLite runtime or set `DACTYL_SQLITE_LIBRARY`; see [Local Dactyl SQLite prerequisite](reference/errors.md#local-dactyl-sqlite-prerequisite). Cloud-backed repositories do not require local SQLite.

---

<div aria-hidden="true"><span id="2-repository-initialization-human-once-per-repo"></span></div>

## 2. Tell your coding agent to use Decapod

Open your preferred coding agent in the project repository and paste:

```text
use decapod in this repo
```

You do **not** run manual repository initialization commands, interactive terminal setup wizards, or manual cloud login choreography. Your coding agent drives setup and continuation directly through Decapod:

- **Inspect first, never reinitialize existing clones:** The agent inspects the repository read-only (zero network calls) to detect whether `.decapod/` is already initialized (`initialized_resume`) or needs first-time local setup (`uninitialized_bootstrap`).
- **Agent-led reconciliation of existing Markdown instructions:** If the repository already has `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `.cursorrules`, or other Markdown project rules, the agent reconciles and preserves those rules and repository authority rather than overwriting or discarding them. Keep `.decapod/OVERRIDE.md` minimal, capturing only genuine project-specific constraints instead of duplicating the embedded Constitution.
- **Personal Memoria vs. shared project knowledge:** Keep **Personal Memoria** (your persistent, user-owned coding preferences and cross-project lessons) separate from **shared project knowledge** (repository-owned `.decapod/memoria/`, living specs, decisions, and `.decapod/governance.json` used by concurrent agents). Personal notes are never copied into project repos and never substitute for project authority or proof.
- **Custody & worktree isolation for parallel work:** When multiple agents work concurrently, each agent claims a scoped task lease, checks for scope overlaps, and runs in its own isolated Git worktree so uncommitted trees never collide and `main`/`master` stays clean (see [Multi-Agent Workflow](workflows/multi-agent.md)).
- **Free local-first OSS & privacy:** Decapod is MIT-licensed, free, local-first open-source software. Default local mode (`backend = "local"`) runs offline with no account, no purchase, and no background telemetry or cloud transmission. Network traffic occurs only when you explicitly configure a hosted team workspace ([Darkmatter](https://decapodlabs.ai/darkmatter/), see [Cloud project routing](reference/cloud-projects.md) and [Darkmatter Boundary](reference/propodus.md)) or remote CI preflights. Optional extensions or Marketplace capabilities are discovered only through verified available capabilities and installed only on your explicit acquisition intent. Existing repo upgrades and legacy imports are documented in [Configuration: Legacy Upgrades](configuration.md#legacy-upgrades-and-config-backups).

---

<div aria-hidden="true"><span id="3-prompt-gate--contract-ingestion-agent-invoked"></span><span id="4-agent-session-custody-agent-invoked"></span><span id="5-claiming-a-task-agent-invoked"></span><span id="6-entering-an-isolated-workspace-agent-invoked"></span><span id="7-decision-time-orientation--reflection-agent-invoked"></span></div>

## 3. Everyday prompts for your coding agent

Once Decapod is active in the repository, keep prompting your coding agent in ordinary language. These six copyable prompts cover everyday work without requiring any CLI ceremony:

```text
use decapod in this repo
```
Sets up or resumes Decapod in the current repository while preserving existing project rules.

```text
what can Decapod do in this repo?
```
Summarizes the active project constraints, validation gates, and verified capabilities available in this repository without mutating files.

```text
configure Decapod to respect [project constraint]
```
Proposes and records a concrete project rule, scope boundary, or protected path in `.decapod/config.toml` or `.decapod/OVERRIDE.md` for your review.

```text
show me what was verified and what remains
```
Reports which checks actually passed against the exact current commit, which earlier receipts are stale, and which obligations or failures remain open.

```text
continue this work with my other agent
```
Prepares a clean handoff so a second coding agent can resume from committed intent, constraints, decisions, and unfinished checks without copying your chat transcript.

```text
if a capability is missing, prepare a reproducible GitHub issue for my review
```
Drafts a redacted, reproducible issue describing the missing capability or bug without exposing private code or secrets, leaving submission to your judgment.

**When your agent should pause and ask you:** Ordinary implementation details stay with the agent, while genuinely unresolved ambiguity, conflicting requirements, protected-path changes, or decisions requiring human authority trigger an explicit question. Decapod never treats an agent's guess as approval and never suggests overriding safeguards to move faster.

At onboarding, decision, and commit boundaries, your coding agent operates the kernel autonomously:

| Stage | Operated autonomously by the coding agent | Purpose |
| --- | --- | --- |
| Read-only onboarding check | Repository discovery | Detect `initialized_resume` vs `uninitialized_bootstrap`, existing instruction files, and next steps with zero mutations or network calls |
| Prompt & contract gate | Prompt safety evaluation & contract ingestion | Screen untrusted input (`"status": "allow"`) and load current binary contracts |
| Session & task claim | Session acquisition & exclusive task lease | Attribute custody and lease exclusive work ownership |
| Worktree isolation | Isolated Git worktree / container provisioning | Keep `main`/`master` untouched on a scoped `agent/<agent>/<task-id>-<topic>` branch |
| Orientation & reflection | Pre-inference orientation & context resolution | Load originating intent, task constraints, living specs, and optional bounded reflection |
| Validation & proof | Governance checkpoint & exact-commit validation | Bind exact candidate `HEAD` to configured proof checks before opening a PR |

By default, the agent stops at PR review; it advances autonomously only where explicitly configured in [Standing Project Delegation](configuration.md#standing-project-delegation). See [Single-Agent & Handoff Workflow](workflows/single-agent.md), [Common Questions](concepts/faq.md), and the [CLI Reference](reference/cli.md) for the machine-facing contract.

---

<div aria-hidden="true"><span id="8-checkpoints-validation-and-proof-agent-invoked"></span></div>

## 4. First Governed Result Walkthrough

Here is how a small, real project change moves from your prompt to inspectable evidence (grounded in recorded runs on the [Proof page](https://decapodlabs.ai/proof.html), cross-host observations in [`#880`](https://github.com/DecapodLabs/decapod/issues/880), and `tests/workunit_verified_proof_1660.rs`). Every governance step below is executed autonomously by your coding agent; you inspect the committed artifacts and exercise judgment on what ships:

1. **You ask for an outcome:** You tell your coding agent, `"Fix the failing retry-backoff test."` The agent claims a scoped task and enters an isolated Git worktree (`agent/<agent-id>/<task-id>-<topic>`), leaving your root checkout untouched.
2. **First attempt hits a failed check:** The agent updates the retry logic, tests, and living specs (`.decapod/managed/specs/`), checkpoints `.decapod/governance.json`, commits the candidate, and runs Decapod's validation gate. Suppose an edge-case test fails: validation exits nonzero with typed blockers and leaves completion unresolved rather than opening a PR.
3. **Agent-led repair and stale-evidence invalidation:** The agent reads the failure diagnostics, repairs the edge case on the same work branch, updates its specs and checkpoint, and commits the revised `HEAD`. Any earlier receipt from the previous commit is automatically marked `stale`; the agent must run validation again on the exact new commit.
4. **Independently inspectable revision-bound evidence:** Once validation passes on the revised `HEAD` against the accepted target branch, the agent publishes the branch and opens a pull request. You inspect the result directly in Git, the PR, `.decapod/managed/specs/`, `.decapod/governance.json`, or [Darkmatter](https://decapodlabs.ai/darkmatter/):
   - Originating intent and isolated branch (`agent/<agent-id>/<task-id>-<topic>`)
   - Exact diffs across code, tests, affected documentation, and living specs
   - Which required checks actually executed and passed against exact candidate `HEAD`
   - Any remaining authority boundary or unresolved work
5. **Switching providers mid-task:** If you stop after step 2 and switch to a different coding agent, the new agent recovers the recorded intent, constraints, decision, revision, and failed check from the committed Git state without your original chat transcript. Uncommitted edits and write authority do not transfer automatically; the new agent acquires fresh custody and earns fresh validation on its own commit. See [Clean-Clone Continuity](workflows/clean-clone-continuity.md).

**Boundary of what proof establishes:** Decapod's validation gate proves that the configured repository gates, specs, custody checks, and tests actually executed and passed against the exact candidate `HEAD` commit (not fabricated self-reports). It does **not** guarantee semantic correctness beyond the configured checks and human review, nor physical confinement of unrestricted host tools. See [Proof & Verification Gates](concepts/proof.md) and [Common Questions](concepts/faq.md).
