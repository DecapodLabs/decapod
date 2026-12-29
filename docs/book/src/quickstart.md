# Quickstart

**Humans do not interface with Decapod. Decapod is an agent interface** - an industrial-grade governance kernel and control-plane driver operated autonomously by coding agents.

Install Decapod once with Homebrew, tell your coding agent to use Decapod in your repository, and let Codex, Claude Code, Cursor, Antigravity, or custom coding agents manage task ownership, isolated Git worktrees, living specs, and exact-commit proof gates in Git. You state desired outcomes and review committed results in Git, pull requests, living specs, `.decapod/governance.json`, or [Darkmatter](https://decapodlabs.ai/darkmatter/).

> **Who runs what:** A **human operator** installs the binary once, prompts their coding agent with the desired outcome, and reviews committed evidence. Humans never run Decapod subcommands on the CLI. **Your coding agent** inspects the repository, initializes or resumes `.decapod/` while preserving existing project rules, and drives the kernel autonomously at decision, workspace, and validation boundaries.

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
- **Preserve existing instructions and authority:** If the repository already has `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `.cursorrules`, or other project rules, the agent preserves those rules and repository authority rather than discarding them.
- **Free offline local default:** Decapod Local (`backend = "local"`) is free, unlimited, offline, and account-independent, including single-machine multi-agent work.
- **Optional shared team state:** When multiple engineers or agents across separate machines need shared durable tasks, decisions, project knowledge, current proof, and unfinished obligations, teams can configure repository-authorized shared custody in [Darkmatter](https://decapodlabs.ai/darkmatter/) (see [Cloud project routing](reference/cloud-projects.md) and [Darkmatter Boundary](reference/propodus.md)). Existing repo upgrades and legacy imports are documented in [Configuration: Legacy Upgrades](configuration.md#legacy-upgrades-and-config-backups).

---

<div aria-hidden="true"><span id="3-prompt-gate--contract-ingestion-agent-invoked"></span><span id="4-agent-session-custody-agent-invoked"></span><span id="5-claiming-a-task-agent-invoked"></span><span id="6-entering-an-isolated-workspace-agent-invoked"></span><span id="7-decision-time-orientation--reflection-agent-invoked"></span></div>

## 3. Hand off your engineering outcome

Once Decapod is active in the repository, ask your coding agent for the engineering outcome you want in ordinary language, for example:

```text
Fix the failing retry-backoff test.
```

(Or, for a UI/UX task: `Improve the terminal interface.`)

You do **not** append CLI choreography or operate Decapod commands manually. The repository entrypoints instruct your coding agent how to operate the kernel autonomously:

| Stage | Operated autonomously by the coding agent | Purpose |
| --- | --- | --- |
| Read-only onboarding check | Repository discovery | Detect `initialized_resume` vs `uninitialized_bootstrap`, existing instruction files, and next steps with zero mutations or network calls |
| Prompt & contract gate | Prompt safety evaluation & contract ingestion | Screen untrusted input (`"status": "allow"`) and load current binary contracts |
| Session & task claim | Session acquisition & exclusive task lease | Attribute custody and lease exclusive work ownership |
| Worktree isolation | Isolated Git worktree / container provisioning | Keep `main`/`master` untouched on a scoped `agent/<agent>/<task-id>-<topic>` branch |
| Orientation & reflection | Pre-inference orientation & context resolution | Load originating intent, task constraints, living specs, and optional bounded reflection |
| Validation & proof | Governance checkpoint & exact-commit validation | Bind exact candidate `HEAD` to configured proof checks before opening a PR |

By default, the agent stops at PR review; it advances autonomously only where explicitly configured in [Standing Project Delegation](configuration.md#standing-project-delegation). See [Single-Agent & Handoff Workflow](workflows/single-agent.md) for mid-task agent handoffs and [Agent API](reference/cli.md) for the machine-facing reference.

---

<div aria-hidden="true"><span id="8-checkpoints-validation-and-proof-agent-invoked"></span></div>

## 4. First Governed Result Walkthrough

Here is what one currently supported, verifiable Decapod run produces in your repository, grounded in recorded runs on the [Proof page](https://decapodlabs.ai/proof.html), cross-host entrypoint observations in [`#880`](https://github.com/DecapodLabs/decapod/issues/880), and the end-to-end fixture in `tests/workunit_verified_proof_1660.rs` (target outcome-only defaults for full duty derivation, outcome-relevant test controls, and unattended push-through-merge are tracked in [`#1981`](https://github.com/DecapodLabs/decapod/issues/1981), [`#1982`](https://github.com/DecapodLabs/decapod/issues/1982), and [`#1983`](https://github.com/DecapodLabs/decapod/issues/1983) as target/in-progress). Every governance step below is executed autonomously by your coding agent; you inspect the committed artifacts and exercise judgment on what ships:

1. **Isolated branch & active custody:** After claiming `<task-id>`, your coding agent works strictly inside `.decapod/workspaces/<worktree>` on branch `agent/<agent-id>/<task-id>-<topic>`, leaving your root checkout untouched.
2. **Authored intent & staged checkpoint:** Before committing edits, the agent updates code, tests, affected documentation, and `.decapod/managed/specs/` (`INTENT.md`, `ARCHITECTURE.md`, `INTERFACES.md`), records trajectory checks and a governance checkpoint in `.decapod/governance.json`, and commits the candidate.
3. **Exact-commit validation & stale-evidence invalidation:** The agent invokes Decapod's validation gate against the exact committed `HEAD` and accepted target branch:
   - If a configured build, test, spec, or policy gate fails, validation exits nonzero with typed blockers and remediation steps so the agent repairs the root cause and revalidates before claiming completion.
   - If the agent edits code and creates a new commit, any earlier green receipt for the previous commit immediately becomes `stale` and cannot admit `VERIFIED` completion or PR creation. The agent must revalidate on the revised `HEAD`.
4. **What you inspect in the final result:** Once validation passes for the exact current commit against the accepted target branch, the agent publishes the work branch, opens a pull request, and reports the verifiable result. You inspect the outcome directly in Git, the pull request, `.decapod/managed/specs/`, `.decapod/governance.json`, or [Darkmatter](https://decapodlabs.ai/darkmatter/):
   - Requested behavior and isolated branch (`agent/<agent-id>/<task-id>-<topic>`)
   - Exact diffs across code, tests, affected documentation, and living specs
   - Which required checks actually executed and passed against exact candidate `HEAD`
   - Current accepted target branch, PR or merge state (`PR opened` vs `merged`), and any unresolved work or authority boundary

**Boundary of what proof establishes:** Decapod's validation gate proves that the configured repository gates, specs, custody checks, and tests actually executed and passed against the exact candidate `HEAD` commit (not fabricated self-reports). It does **not** guarantee semantic correctness beyond the configured checks and human review, nor physical confinement of unrestricted host tools. See [Proof & Verification Gates](concepts/proof.md).
