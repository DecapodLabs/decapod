# Quickstart

Install Decapod once with Homebrew and tell your coding agent to use Decapod in your repository so Codex, Claude Code, Cursor, Antigravity, or custom coding agents keep task ownership, isolated Git worktrees, living specs, and exact-commit proof gates in Git. Under the hood, those workflows run on Decapod's local-first metacognitive governance kernel.

> **Who runs what:** A **human operator** installs `decapod` once and prompts their coding agent in the project repository. **Your coding agent** (Codex, Claude Code, Cursor, Antigravity, or a custom agent client) inspects the repository (`decapod onboarding --format json`), handles non-interactive setup while preserving existing project instructions and authority, and invokes Decapod automatically at decision, workspace, and validation boundaries.

---

<div aria-hidden="true"><span id="1-installation-human"></span></div>

## 1. Install the binary (Human)

Install Decapod with **Homebrew** (recommended):

```sh
brew install decapodlabs/tap/decapod
```

Homebrew installs prebuilt native binaries for Apple Silicon and Intel macOS as well as ARM64 and x86-64 Linux via [`DecapodLabs/homebrew-tap`](https://github.com/DecapodLabs/homebrew-tap), with no Rust toolchain required. Upgrade later with `brew upgrade decapodlabs/tap/decapod`.

### Alternative installation methods

If you prefer Cargo or Nix:

```bash
# Cargo prebuilt binary (requires Rust/Cargo + cargo-binstall):
cargo binstall decapod

# Or compile directly from crates.io with locked dependencies:
cargo install decapod --locked

# Or install with Nix flakes:
nix profile install github:DecapodLabs/decapod
```

**Storage runtime note:** New free installations default to `backend = "state"` (Git-native sibling `<repo>.decapod` sidecar + host-local `witnesses.db`, creating zero `.decapod/data/decapod.db` files). Legacy SQLite opt-in mode (`backend = "local"`) uses a host SQLite shared library via Dactyl; if `decapod` reports `LOCAL_SQLITE_RUNTIME_REQUIRED`, install your OS SQLite runtime or set `DACTYL_SQLITE_LIBRARY` (see [Local Dactyl SQLite prerequisite](reference/errors.md#local-dactyl-sqlite-prerequisite)). State and Darkmatter repositories do not require local `decapod.db`.

---

<div aria-hidden="true"><span id="2-repository-initialization-human-once-per-repo"></span></div>

## 2. Tell your coding agent to use Decapod

Open your preferred coding agent in the project repository and paste:

```text
use decapod in this repo
```

You do **not** need to run manual repository initialization commands, interactive terminal setup wizards, or manual cloud login choreography. Your coding agent drives setup and continuation directly through Decapod:

- **Inspect first, never reinitialize existing clones:** The agent runs `decapod onboarding --format json` (read-only, zero network calls) to detect whether `.decapod/` is already initialized (`initialized_resume`) or needs first-time local setup (`uninitialized_bootstrap`).
- **Preserve existing instructions and authority:** If the repository already has `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `.cursorrules`, or other project rules, the agent preserves those rules and repository authority rather than discarding them.
- **Free offline Git-native default:** Decapod State (`backend = "state"`) is free, unlimited, offline, and account-independent, including single-machine multi-agent work, with zero local `decapod.db` files. Existing `backend = "local"` repositories stay compatible across refreshes, and explicit `--backend local` remains available.
- **Optional shared team state:** When multiple engineers or agents across separate machines need shared durable tasks, decisions, project knowledge, current proof, and unfinished obligations, teams can configure repository-authorized shared custody in [Darkmatter](https://decapodlabs.ai/darkmatter/) (see [Cloud project routing](reference/cloud-projects.md) and [Darkmatter Boundary](reference/propodus.md)). Existing repo upgrades and legacy JSONL imports are documented in [Configuration: Legacy Upgrades](configuration.md#legacy-upgrades-and-config-backups).

---

<div aria-hidden="true"><span id="3-prompt-gate--contract-ingestion-agent-invoked"></span><span id="4-agent-session-custody-agent-invoked"></span><span id="5-claiming-a-task-agent-invoked"></span><span id="6-entering-an-isolated-workspace-agent-invoked"></span><span id="7-decision-time-orientation--reflection-agent-invoked"></span></div>

## 3. Hand off your engineering outcome

Once Decapod is active in the repository, ask your coding agent for the engineering outcome you want in ordinary language, for example:

```text
Fix the failing retry-backoff test.
```

(Or, for a UI/UX task: `Improve the terminal interface.`)

You do **not** need to append `"Read AGENTS.md, claim a task, write tests, update docs, commit, push, merge"` or operate Decapod commands manually. Your repository entrypoints tell the agent how to identify concrete improvements, perform the implementation, add or update meaningful tests, keep affected documentation and living specs aligned, repair failures, and deliver through the repository's configured endpoint. By default, the agent stops at PR review; it advances autonomously only where explicitly configured in [Standing Project Delegation](configuration.md#standing-project-delegation).

At onboarding, decision, and commit boundaries, your agent invokes the kernel:

| Stage | Agent command | Purpose |
| --- | --- | --- |
| Read-only onboarding check | `decapod onboarding --format json` | Detect `initialized_resume` vs `uninitialized_bootstrap`, existing instruction files, and exact next steps with zero mutations or network calls |
| Prompt & contract gate | `printf '%s' '<prompt>' \| decapod eval --stdin --format json` & `decapod docs ingest` | Screen untrusted input (`"status": "allow"`) and load current binary contracts |
| Session & task claim | `decapod session acquire` & `decapod todo claim --id <task-id>` | Attribute custody and lease exclusive work ownership |
| Worktree isolation | `decapod workspace ensure --branch agent/<agent>/<task-id>-<topic>` | Keep `main`/`master` untouched (`--container` when `container_workspaces = true`) |
| Orientation | `decapod infer orientation --task-id <task-id>` & `decapod rpc --op context.resolve` | Load task constraints, living specs, and optional bounded reflection |
| Validation & proof | `decapod govern artifacts checkpoint ...` & `decapod validate` | Bind exact candidate `HEAD` to configured proof checks |

See [Single-Agent & Handoff Workflow](workflows/single-agent.md) and the [CLI Reference](reference/cli.md) for full flag contracts and mid-task agent handoffs.

---

<div aria-hidden="true"><span id="8-checkpoints-validation-and-proof-agent-invoked"></span></div>

## 4. First Governed Result Walkthrough

Here is what one currently supported, verifiable Decapod run produces in your repository, grounded in recorded runs on the [Proof page](https://decapodlabs.ai/proof.html), cross-host entrypoint observations in [`#880`](https://github.com/DecapodLabs/decapod/issues/880), and the end-to-end fixture in `tests/workunit_verified_proof_1660.rs` (target outcome-only defaults for full duty derivation, outcome-relevant test controls, and unattended push-through-merge are tracked in [`#1981`](https://github.com/DecapodLabs/decapod/issues/1981), [`#1982`](https://github.com/DecapodLabs/decapod/issues/1982), and [`#1983`](https://github.com/DecapodLabs/decapod/issues/1983) as target/in-progress):

1. **Isolated branch & active custody:** After claiming `<task-id>`, your agent works strictly inside `.decapod/workspaces/<worktree>` on branch `agent/<agent-id>/<task-id>-<topic>`, leaving the root checkout untouched.
2. **Authored intent & staged checkpoint:** Before committing edits, the agent updates code, tests, affected guidance, and `.decapod/managed/specs/` (`INTENT.md`, `ARCHITECTURE.md`, `INTERFACES.md`), records checks in `.decapod/governance.json` (`decapod govern trajectory record`), and runs:

```bash
git add <authored-paths>
decapod govern artifacts checkpoint --id <checkpoint-id> --summary "Implement fix and update specs"
git add .decapod/governance.json
git commit -m "Implement governed change"
```

3. **Validation binds to the exact `HEAD` commit:** The agent runs:

```bash
decapod validate
```

   - If a configured build, test, spec, or policy gate fails, `decapod validate` exits nonzero with typed blockers and remediation steps so the agent can repair the failure and revalidate before claiming completion.
   - **Stale-evidence invalidation:** If the agent fixes code and creates a new commit, any earlier green receipt for the previous commit immediately becomes `stale` and cannot admit `VERIFIED` completion or PR creation. The agent must run `decapod validate` again on the revised `HEAD`.
4. **Visible proof in the final result:** Once `decapod validate` passes for the exact current commit against the accepted target branch, the agent publishes or advances to the authorized endpoint (`decapod workspace publish` and `decapod todo done --id <task-id> --validated`) and reports the verifiable result:
   - Requested behavior and isolated branch/worktree (`agent/<agent-id>/<task-id>-<topic>`)
   - What changed across code, tests, affected documentation, and living specs
   - Which required checks actually ran and passed against exact candidate `HEAD`
   - Current accepted target branch, PR or merge state (`PR opened` vs `merged`), and any unresolved work or authority boundary

```bash
decapod workspace publish
decapod todo done --id <task-id> --validated
```

**Boundary of what proof establishes:** `decapod validate` proves that the configured repository gates, specs, custody checks, and tests actually executed and passed against the exact candidate `HEAD` commit (not fabricated `record-proof` claims). It does **not** guarantee semantic correctness beyond the configured checks and human review, nor physical confinement of unrestricted host tools. See [Proof & Verification Gates](concepts/proof.md).
