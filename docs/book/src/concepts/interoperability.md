# BYOA & Interoperability

Decapod is built for **Bring Your Own Agent (BYOA)** workflows. An engineering team does not have to standardize on a single AI IDE, proprietary chat UI, or central orchestration daemon. **Codex, Claude Code, Cursor, Antigravity, and custom agent clients** all interact with the same repository kernel through the same agent-facing CLI and structured RPC contract.

> **Human/agent boundary:** Humans do not interface with Decapod on the CLI. Humans state engineering outcomes, switch providers at will, and review committed outcomes in Git, pull requests, or Darkmatter. Coding agents autonomously invoke Decapod's CLI, structured RPC, and transport adapters at decision, custody, and validation boundaries.

## The right to leave

> Changing AI providers should leave your team able to recover the goal, the rules, the decisions and the evidence behind the work.

This Decapod Labs principle ([The right to leave](https://decapodlabs.ai/#right-to-leave)) applies to every AI provider you use — and to Decapod Labs itself.

- **Committed repository records survive any provider switch:** Your originating intent (`raw_intent`), working interpretation (`refined_intent`), constraints, recorded decisions, living specifications (`.decapod/managed/specs/*`), project configuration (`.decapod/config.toml`), trajectory, and historical validation receipts live as plain committed files in Git (`.decapod/governance.json` and Markdown specs).
- **Independent inspection without the original agent (or Decapod):** Because committed records are ordinary JSON and Markdown files anchored to Git SHAs, a human or any replacement agent can read them directly with `git` and `jq` — with zero access to the previous provider's chat transcript and without needing the original agent or even a Decapod binary to inspect what was committed.
- **Explicit separation from workspace-only and external stores:** Local runtime state (uncommitted working-tree edits, host-local witness/lease stores, `.decapod/managed/sessions/`, vendor chat logs, and optional external Memoria stores) does **not** ship in Git. Leaving a workstation or provider leaves behind anything that was never committed.
- **Authority does not transfer automatically:** Cloning a repository or switching to a new coding agent never transfers uncommitted work, active task leases, or write authority. A replacement agent must establish fresh authorized custody and earn fresh exact-commit verification on any new commit it produces.

For a concrete, reproducible mid-task failed-check walkthrough, see [Clean-Clone Continuity](../workflows/clean-clone-continuity.md).

## How heterogeneous agents bind to one repository

1. **Repository entrypoints (`AGENTS.md`, `CLAUDE.md`, `CODEX.md`, `GEMINI.md`):** Generated when the agent initializes Decapod and refreshed across upgrades so any supported agent client opening the repository reads the same autonomous governance contract (prompt safety gate, contract ingestion, session custody, task claiming, worktree isolation, and exact-commit validation).
2. **Process-level agent CLI & Decapod-specific structured RPC:** Agents invoke Decapod's ephemeral CLI or structured RPC surface (`--op <op> --params <json>`, `--stdin`, or authenticated loopback HTTP). Every call exits on completion; durable state stays in `.decapod/` and Git.
3. **Compatibility by explicit contract, not blanket claims:** Agents discover supported operations and extensions at runtime via `interop.manifest` and negotiate compatibility via `interop.negotiate` against profile `decapod.interop` (`v1`, supporting extensions `receipts`, `interlocks`, `projections`, and `context-capsule`).

The manifest (`src/decapod/core/interop.rs`) separates **implementation status** from **verification state**: static source coverage maps default to `not_run`, and `interop.manifest` explicitly declares that it describes capabilities rather than authorizing actions or proving live conformance.

## Link Decapod into a Rust host

Hosts embedding Decapod directly as a library pin the reviewed Decapod release in the host's Cargo manifest and commit the host's `Cargo.lock`, building with `cargo build --locked`. Record the published crate checksum, signed release source, toolchain, and resulting host binary digest alongside each host build. Build the v0.181.9 example with the exact dependency shown below.
[Example source](https://github.com/DecapodLabs/decapod/blob/1cdac9aa5ebd591f8f2846c48093240fff207c04/examples/embedded_host.rs)

```toml
[dependencies]
decapod = "=0.181.9"
```

The host calls `negotiate_library_compatibility` with its independently reviewed kernel version range, required operations, and profiles. Require a compatible verdict before enabling those operations. Then call `discover_project_library` read-only to establish the repository's state. For a new trusted Local repository, explicit host approval can authorize `initialize_project_library`. Use `LibraryRpcRequest` with the caller's explicit repository path and actor identity. The host owns credentials, execution policy, and handling of any uncertain effect.

For a rollout or rollback, quiesce writers and take a consistent backup with the repository's storage backend before testing a version change. Preserve the matching repository/worktree state and required durable evidence. Keep credentials and machine-private runtime files out of Git. On a disposable copy, run compatibility negotiation and discovery, then verify the Local operations the host intends to expose. Keep the previous locked host artifact available. Before rolling back, recheck its compatibility with the current repository and storage. If an upgrade migrated the repository or its store past what that host supports, preserve any subsequent durable work and recover from the matching pre-upgrade snapshot through the backend's supported procedure. Resume writes only after discovery, custody, and proof have been verified on the recovered state.

The v0.181.9 example was separately built against the registry package and exercised on a clean Local fixture with no Decapod executable on `PATH`. For a read-only `schema.get(todo)` probe on macOS arm64, the warmed linked call measured 49 microseconds median and the standalone CLI RPC measured 10.17 milliseconds median with process startup and output transport. Both returned the same result. The sample measures one operation on one machine.

## Bounded protocol and host adapters (MCP, A2A, Integration CLI)

In addition to the agent CLI and structured RPC, the current binary ships three bounded, daemonless interoperability adapters for coding-agent hosts that preserve repository-local authority:

- **Local stdio MCP adapter (`decapod mcp serve|schema|config`):** Exposes 6 typed tools and 4 redacted `decapod://` resources over local stdio JSON-RPC 2.0 (`2025-03-26`, `2024-11-05`; `auto`, `jsonl`, or `content-length` framing). Transport defaults to read-only; `--allow-mutations` is required for guarded writes.
- **Bounded A2A adapter (`decapod a2a card|handoff|serve|send`):** Emits a local Agent Card and validates bounded handoff envelopes fail-closed against local repository ground truth (`imported_authority_granted: false`). The opt-in authenticated loopback HTTP adapter remains bounded (`INV-DAEMONLESS`) and non-authoritative; Decapod does **not** ship a persistent hosted A2A task server.
- **Conflict-safe host packaging:** Emits an honest 6-host compatibility matrix (`codex`, `claude-code`, `antigravity`, `opencode`, `grok-build`, `pi`) and installs or rolls back host discovery configs without clobbering unrelated user settings.

Across all three surfaces, Decapod preserves three hard distinctions:
1. **Local protocol conformance is not live vendor-host activation:** Passing local stdio/HTTP adapter tests does not by itself prove end-to-end activation inside a specific third-party host CLI or IDE.
2. **Cooperative host hooks are not security boundaries:** Host hooks can be disabled, bypassed by direct shell/git execution, or fail open on errors; final enforcement remains in Decapod's kernel custody gates, OS/container isolation, and Git/forge branch protection.
3. **Adapter discovery never proves delivery:** Listing or calling MCP tools or inspecting an A2A Agent Card never substitutes for exact-candidate validation proof.

## Identity and custody across agent clients

- **Local cooperative identity:** `DECAPOD_AGENT_ID` and agent session custody attribute local task claims, workspace leases, and trajectory entries. Session handshakes record tamper-evident `identity_assertions`, where environment-supplied agent/provider names remain `self-declared` and `unverified` unless backed by a trust root.
- **Cloud-backed identity (`repo.backend = "darkmatter"`):** Task custody routes through Dactyl to a hosted service that independently verifies the authenticated account and repository permission on every request; copying another agent's `DECAPOD_AGENT_ID` label never grants cloud repository access (see [Cloud sign-in and task access](../reference/propodus.md)).
- **Shared durable custody:** Because plans, claims, trajectories, living specs, and validation receipts live in `.decapod/governance.json`, `.decapod/managed/specs/*`, and the task store, switching agent clients never strands context inside a closed chat window.

## Concrete journey: switching agents mid-task

Suppose you start a change in **Codex**, stop midway, and open **Claude Code** or **Cursor** on the same repository:

1. **First agent leaves durable state:** Codex claimed the task, worked in an isolated worktree, recorded scope, decisions, and checks in `.decapod/governance.json`, updated living specs, and yielded or handed off the task.
2. **Second agent resumes with zero recap:** You open Claude Code and tell it to continue the task. Claude Code acquires its own session, inspects the committed task state, governance artifacts, and orientation context, and immediately sees the originating intent, modified files, unresolved obligations, and any prior failed checks.
3. **Proof must still be earned on the final commit:** Any new edits by the second agent require fresh trajectory updates, checkpoints, and exact-commit validation on the resulting commit before publication.

## Negative cases & enforcement evidence

| Failure Case | Kernel Behavior | Source / Test Evidence |
| --- | --- | --- |
| **Unregistered RPC op** | Returns `unknown_op` without creating `.decapod/` or session files. | `tests/interop_conformance.rs::unregistered_rpc_is_rejected_before_project_startup` |
| **Malformed or duplicate JSON keys** | Refused before `interop.negotiate` or RPC dispatch; never silently drops a required extension. | `tests/interop_conformance.rs::malformed_rpc_parameters_cannot_drop_required_negotiation` |
| **Conflicting task claim** | Exclusive claim by Agent A blocks Agent B unless handed off, yielded, or expired. | `tests/unit/core/fleet_coord_tests.rs`, `tests/todo_enforcement.rs` |
| **Expired custody lease** | Claim lease expires after its lease window unless renewed; expired leases are surfaced to agents during fleet inspection. | `tests/unit/core/fleet_coord_tests.rs::lease_expiry_and_reclaim_rules` |
| **Stale proof after edits** | Prior validation receipt no longer satisfies current commit; validation must pass on the new commit. | `tests/interop_conformance.rs::stale_evidence` |
| **Inaccessible repo or Cloud denial** | `repository_denied` or `action_required` halts without SQLite fallback; validation requires a valid workspace and accepted target. | `tests/cloud_managed_session.rs` |
