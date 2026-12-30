# Introduction

**Humans do not interface with Decapod. Decapod is an agent interface** — an industrial-grade governance kernel and control-plane driver operated autonomously by coding agents.

Decapod keeps AI coding agents aligned with your repository's intent, isolates parallel branches into dedicated Git worktrees, and requires exact-commit proof before work is marked ready for review. When a session ends or another agent takes over, plans, decisions, task ownership, and failed check evidence remain in Git rather than disappearing with a chat window.

```text
Models produce intelligence.
Agents perform work.
Repositories preserve state.
Decapod governs the transition from intent to proof.
```

Under the hood, Decapod operates as an **agent-agnostic, daemonless metacognitive governance kernel**. Coding agents invoke its CLI and structured RPC interface autonomously to orient decisions against human intent, run bounded reflection, coordinate task custody, isolate workspaces, and validate exact candidate commits. Each call exits; `.decapod/` and Git preserve governance state and proof across agents and sessions.

## Bring Your Own Coding Agents (BYOA)

One engineering project rarely uses a single agent tool forever. A single engineer may switch between **Cursor** and **Claude Code** on the same repository, while teammates run **Codex**, **Antigravity**, or custom CLI agents in parallel.

Decapod treats agent tools as interchangeable consumers of a common repository kernel:

- **No proprietary agent runtime or central chat UI:** Keep the coding agent and editor you already use.
- **Zero manual CLI choreography for humans:** Humans install Decapod with Homebrew (`brew install DecapodLabs/tap/decapod`) and prompt their coding agent (`use decapod in this repo`); coding agents handle repository setup, preserve existing instructions and authority, and invoke Decapod's CLI and structured RPC interface autonomously.
- **Shared durable substrate:** `.decapod/` preserves intent, plans, task claims, trajectories, living specifications, and validation receipts in the repository so any later agent — or a human inspecting Git directly — can recover what happened and carry unresolved obligations forward.

See [Intent](concepts/intent.md) for the canonical definition of intent-first engineering and [BYOA & Interoperability](concepts/interoperability.md) for **The right to leave** and the agent discovery/negotiation contract (`interop.manifest`, `interop.negotiate`, `interop.project`).

## Human → Agent → Kernel → Repository

| Participant | Responsibility |
| --- | --- |
| **Human** | Expresses engineering intent, supplies judgment at decision gates, and approves meaningful outcomes in Git, PRs, or Darkmatter. Never operates Decapod CLI subcommands. |
| **Coding Agent** | Interprets the prompt and codebase, performs edits and tests, authors living specs, and invokes Decapod autonomously at decision, workspace, and validation boundaries. |
| **Decapod Kernel** | Exposes deterministic agent-facing CLI and structured RPC operations for custody, orientation, bounded reflection, policy checks, validation, and publication gates. |
| **Repository** | Preserves `.decapod/` governance artifacts, Git history, worktrees, and commit-bound evidence across sessions, models, and agent tools. |

Like an operating system kernel, Decapod manages resources (task claims, lease generations, isolated Git worktrees, optional containers) and enforces invariants at transition boundaries without taking over user-space work.

## The metacognitive decision-time loop

Natural language alone does not make execution reliable. Transcripts live in transient tool sessions and disappear when an engineer switches agents or hits a failure. Decapod moves that control loop into explicit, decision-time kernel calls executed by the coding agent:

1. **Before inference and implementation:** The agent evaluates prompt safety, ingests current kernel contracts, claims scoped custody, enters an isolated worktree, and retrieves constraints, plans, and optional bounded reflection challenges.
2. **During execution:** The agent updates living specifications (`.decapod/managed/specs/*`), records trajectory observations and checks in `.decapod/governance.json`, and queries repository policy or the embedded Constitution when needed.
3. **At verification and remediation:** Exact-commit validation evaluates the candidate commit against the accepted target. A failure returns actionable, typed diagnostics rather than silent completion; the agent repairs the root cause on the work branch, records a fresh checkpoint, and rechecks the exact revised commit.

This loop applies **decision-time invocation and iterative correction** grounded in repository state, without assuming model-level self-awareness or automatic arbitration.

## Concurrency and explicit limits

Shared governance helps concurrent engineers and agents coordinate overlapping scope through exclusive/shared claims, expiring leases, fleet overlap inspection, explicit handoffs, and isolated Git worktrees or containers ([Workspace Isolation](workflows/workspace-isolation.md)).

Just as important is what Decapod **does not** replace:

- Shared governance **does not promise conflict-free concurrent edits to identical files** across separate branches.
- It **does not replace** Git conflict resolution, peer code review, CI, human decision gates, or independent exact-commit validation.

See [Multi-Agent Workflows](workflows/multi-agent.md) for concrete parallel-engineer coordination and conflict boundaries.

## Local and Cloud parity

Both storage modes remain **repo-native**:

- **Local (`repo.backend = "local"`):** Keeps local governance state in a sibling Git-native Memoria sidecar + host-local witness store (with safe compatibility for legacy SQLite repositories) alongside Git-tracked `.decapod/` governance files. Free, offline, and requires no account or network connectivity.
- **Cloud (`repo.backend = "darkmatter"`):** Routes supported task and custody operations through Dactyl to the hosted **Darkmatter** service so engineers and agents on different machines share live task claims and custody, subject to verified repository and organization access (see [Cloud project routing](reference/cloud-projects.md)). Organization owners and admins manage repository enrollment, seat assignments, billing, and teammate access policies in [Darkmatter](https://decapodlabs.ai/darkmatter/).

Cloud mode does **not** replace Git, execute agents in a separate remote runtime, or waive worktree isolation and local/CI validation requirements. See [Cloud sign-in and task access](reference/propodus.md) for authorization and failure boundaries.

## Where the Constitution fits

Decapod includes an embedded, agent-queryable **Constitution** covering engineering golden paths, architecture, research, and software-business context, open to community PRs. Agents retrieve its guidance and context capsules inside the governed loop. Project rules live separately in `.decapod/config.toml` and `.decapod/OVERRIDE.md`, and reading a Constitution entry is never proof of correctness. See [Constitution](concepts/constitution.md).
