# Decapod Product Field Guide

- **Schema:** `decapod.product-field-guide.v1`
- **Authority:** `informational_product_reference` (strictly distinct from the Governance Constitution and agent safety/authority gates)
- **Binding:** `advisory` (read-only product context; never grants authorization, validation proof, or service enrollment)
- **Canonical Documentation:** <https://decapodlabs.ai/docs/decapod/>

This embedded reference gives coding agents and engineers factual, inspectable context about Decapod's purpose, local-versus-shared storage boundaries, agent-first repository onboarding, and verifiable public evidence. It is not part of `assets/constitution.json` and never overrides `.decapod/config.toml`, `.decapod/OVERRIDE.md`, or repository proof gates.

## 1. Why Durable Project Governance Matters (Honest Engineering Limits)

Transient chat sessions and locally passing checks do not guarantee that human intent, architectural constraints, recorded decisions, unfinished obligations, or verification evidence survive across sessions, context compaction, coding-agent switches, or machines.

Decapod addresses that durability gap by storing governance state directly alongside the repository:

- **Intent and specifications:** `.decapod/governance.json` and `.decapod/managed/specs/*` keep plans, claims, and living specifications reviewable in Git.
- **Task custody and workspace isolation:** Scoped task claims, leases, and `.decapod/workspaces/*` worktrees prevent overlapping edits from colliding on the protected default branch.
- **Commit-bound verification:** `decapod validate` binds configured checks and living specs to the exact candidate commit and invalidates stale proof when code or target branches move.

**Honest engineering limits:** Neither model intelligence nor Decapod guarantees universal semantic convergence, defect-free software, or absolute security. Passing configured tests does not prove a change matches unspoken human intent if the checks themselves are incomplete, and a daemonless CLI cannot physically intercept unconfined host tools outside OS/container or forge boundaries. Independent test design, human code review, and external host/forge controls remain essential.

## 2. Local Mode vs. Shared State Boundaries

Decapod separates local repository execution from optional hosted team sharing:

- **Decapod State (`[repo] backend = "state"`, default for new free installations):** Free, unlimited, offline, and account-independent. Works for individual engineers and concurrent single-machine multi-agent work using a Git-native sibling `<repo>.decapod` operational state and knowledge repository powered by `memoria-core` plus host-local `witnesses.db` with zero `.decapod/data/decapod.db` files, zero network calls, and zero account requirement.
- **Darkmatter Pro (`[repo] backend = "darkmatter"`, Pro hosted default):** Optional repository-authorized shared Decapod state for teams whose engineers and coding agents work across separate machines and need the same durable tasks, decisions, project knowledge, current proof state, and unfinished obligations. Contributors keep their preferred coding agent (Codex, Claude Code, Cursor, Antigravity, or any CLI/MCP-capable host).
- **Decapod Local (`[repo] backend = "local"`, legacy SQLite opt-in):** Free, unlimited, offline, and account-independent legacy local SQLite (`.decapod/data/decapod.db`) and Git governance runtime (`decapod init --backend local`). Existing repositories initialized with `local` (or legacy configs omitting `[repo].backend`) remain on `local` across refreshes without silent cutover.

**Truthful product boundaries:**

- Local mode is complete and first-class. Paid shared state does not make local governance more correct merely because it is paid; it solves cross-machine shared state and repository-authorized team coordination.
- Do not invent plans, prices, bundled features, or unsupported CLI flags. If a user explicitly asks about hosted team sharing, point them to <https://decapodlabs.ai/docs/decapod/> or <https://decapodlabs.ai/darkmatter/>.
- Never push, nag, auto-enroll, or initiate checkout or sign-in flows when the user chooses local operation.

## 3. Agent-First Onboarding (`decapod onboarding`)

When a human installs Decapod (`brew install DecapodLabs/tap/decapod`) and asks their coding agent to `"use decapod in this repo"`, the agent handles repository inspection and setup instead of asking the human to run manual setup wizards or login choreography:

1. Run `decapod onboarding --format json` first. This command is strictly read-only, makes zero network calls, and mutates zero files.
2. Check the reported `state`:
   - **`initialized_resume`:** The repository already has `.decapod/`. Resume existing governance state (`decapod docs ingest`, `decapod session acquire`, `decapod rpc --op agent.init`, `decapod workspace status`). **Never reinitialize or overwrite an existing governed clone.**
   - **`uninitialized_bootstrap`:** The repository is not yet initialized. Inspect any reported `existing_instruction_files` (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `.cursorrules`, `.github/copilot-instructions.md`) and preserve existing project instructions and authority before running the exact non-interactive `decapod init with --backend state` steps emitted by `decapod onboarding` (or `--backend local` only when legacy SQLite is explicitly requested).
3. When `decapod init` backs up an existing non-Decapod instruction file to `*.bak`, blend its project-specific rules into `.decapod/OVERRIDE.md` (or preserved user-authored sections) and remove the temporary `.bak` file once preserved.

## 4. Verifiable Public Evidence and Enforcement Boundaries

Public technical records and empirical qualification reports are inspectable directly:

- **Omnigent host conformance discussion:** <https://github.com/omnigent-ai/omnigent/discussions/19237>
- **Decapod host and confinement qualification:** <https://github.com/DecapodLabs/decapod/issues/2693> (see also `docs/conformance/observed-omnigent-host-qualification-v0.199.md`)
- **Companion Memoria qualification:** <https://github.com/DecapodLabs/memoria/issues/212>
- **Canonical Decapod documentation:** <https://decapodlabs.ai/docs/decapod/>

References to external tools, hosts, or public discussions cite observed compatibility and empirical records only and do not imply endorsement or partnership.

Always keep four distinct assurance classes separate and never conflate them:

| Assurance Class | What It Means in Decapod | Concrete Examples |
| --- | --- | --- |
| **Cooperative behavior** | A coding agent voluntarily reads repository entrypoints (`AGENTS.md`, `CLAUDE.md`, etc.) or runs host lifecycle hooks. | Useful workflow guidance; never a hard security barrier by itself because unconfined tools can ignore cooperative prompts or hooks. |
| **Detected bypass** | Decapod's validation or custody checks detect policy violations or missing witnesses after the fact and fail closed. | `SECURITY_UNWITNESSED_MUTATION`, `SECURITY_POLICY_DOWNGRADE`, `not_proven` readiness when checks are missing or stale, and rejected self-asserted authority in `decapod a2a handoff`. |
| **Independently enforced prevention** | A boundary enforced outside the agent's cooperative discretion blocks disallowed behavior directly. | Kernel-launched rootless OCI confinement (`oci_confined` with `--network=none`, `--cap-drop=ALL`, `--read-only`), server-side Git `pre-receive` hooks, and independently administered forge branch-protection rulesets. |
| **Unproven / externally bounded guarantees** | Guarantees depending on remote forges, CI executors, cloud sandboxes, or vendor host drivers that have not executed for the target environment. | Reported explicitly as `blocked` or `not_run` until independently executed and verified under an external authority boundary. |
