# Common Questions

Plain-English answers to common questions about what Decapod does, what it does not enforce, how it works alongside your coding agent, and when human judgment is needed.

## What does Decapod do?

Decapod is a local-first governance kernel that coding agents operate autonomously inside your repository. Humans do not interface with Decapod on the CLI: you install the binary once (`brew install DecapodLabs/tap/decapod`), tell your coding agent `"use decapod in this repo"`, and keep prompting in ordinary language. Your agent uses Decapod to record originating intent, follow project rules and constraints, work in isolated Git worktrees, track decisions and living specifications, and run your repository's real validation checks against the exact candidate commit before opening a pull request.

## What does Decapod not enforce?

Decapod is honest about its boundaries. It rejects unsupported transitions through its own interface and blocks governed publication when required evidence is missing or stale, but it cannot physically stop an unrestricted agent from editing files or invoking Git directly outside Decapod. Enforcing all host operations requires controls at the host, operating-system, container, and Git forge branch-protection layers (see the [enforcement map](convergence.md#where-enforcement-actually-lives)). Likewise, a passing validation run proves that the configured checks actually executed against the exact candidate commit under accepted policy; it does not prove semantic correctness beyond what those checks and human review actually test, and an agent-approved plan state is never a substitute for authenticated human approval.

## Does Decapod replace my coding agent, model, or issue tracker?

No. Decapod is not an agent, model provider, orchestrator, or task tracker. You keep your preferred coding agent (such as Cursor, Claude Code, Codex, Antigravity, or custom clients), harness, and model, and you keep your existing issue tracker (GitHub Issues, Linear, Jira, and others) as an optional organizational intake surface. Decapod governs accepted work at the repository execution layer without claiming universal compatibility with every third-party host feature; exact host qualification is reported honestly in [BYOA & Interoperability](interoperability.md).

## What stays local, what ships in Git, and how does Personal Memoria differ from shared project knowledge?

Committed governance state — originating and refined intent, constraints, decisions, trajectories, living specifications (`.decapod/managed/specs/*`), minimal project-specific overrides (`.decapod/OVERRIDE.md`), project configuration (`.decapod/config.toml`), and historical validation receipts in `.decapod/governance.json` — lives in Git so reviewers, CI, and replacement agents can inspect it from any clean clone (see [Clean-Clone Continuity](../workflows/clean-clone-continuity.md)). Uncommitted working-tree edits, local session tokens, host-local witness/lease state, and agent chat transcripts stay on your workstation and never ship in Git.

**Personal Memoria** is persistent, user-owned knowledge for your own coding preferences and cross-project lessons; it stays under your control outside project repositories, is never silently scanned from ambient home directories or copied into a repo, and never grants authority or attests proof. **Shared project knowledge** lives with the repository (`.decapod/memoria/`, living specs, and `.decapod/governance.json`, or optional [Darkmatter](https://decapodlabs.ai/darkmatter/) for multi-machine teams) so concurrent agents coordinate from the same project truth while keeping task custody and Git worktrees isolated (see [Multi-Agent Workflow](../workflows/multi-agent.md), [Cloud project routing](../reference/cloud-projects.md), and [Darkmatter sign-in and task access](../reference/propodus.md)).

## How does Decapod handle existing Markdown instructions and privacy?

When a repository already contains `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `.cursorrules`, or other Markdown instructions, your coding agent reconciles and preserves those existing rules and repository authority rather than overwriting them. Project-specific additions in `.decapod/OVERRIDE.md` are kept intentionally minimal rather than duplicating the embedded Constitution.

Decapod is MIT-licensed, free, local-first open-source software. In default local mode (`repo.backend = "local"`), it runs completely offline with no account, no purchase, and zero telemetry or cloud transmission. Network communication happens only when you explicitly enable an external integration such as hosted Darkmatter team custody or remote CI preflights.

## When are humans actually needed?

Decapod removes repetitive context reconstruction so your attention stays on engineering judgment rather than reminding every new session what the project is trying to do. Humans remain essential whenever requirements are genuinely ambiguous, when tradeoffs cross repository or product boundaries, when protected policies or approval gates require human authority, and when reviewing pull requests and committed evidence before merge.

## What is included in the free core vs. optional extensions?

The free, offline local core of Decapod is complete and useful on its own with no sign-in, subscription, or purchase required. Optional team sharing in [Darkmatter](https://decapodlabs.ai/darkmatter/) and optional extensions or Marketplace capabilities are strictly opt-in: extensions are discovered only through verified available capabilities and installed only on your explicit acquisition intent, never silently added or required to govern local repositories.

## How should I report bugs or propose missing capabilities?

If you hit a bug or need a capability that Decapod does not yet support, you can ask your coding agent `"if a capability is missing, prepare a reproducible GitHub issue for my review"`. Review the draft before posting to confirm that it includes minimal reproduction steps and removes any private repository content, credentials, or secrets, then submit it on [GitHub Issues](https://github.com/DecapodLabs/decapod/issues). Issues are triaged in the public tracker without an automatic or same-day fix SLA.

## Why are living specifications authored by the agent and committed in Git?

Living specifications (`.decapod/managed/specs/*`) move the coding agent's working interpretation out of a transient chat window and into a reviewable, versioned artifact alongside the code. Because they record the agent's interpretation rather than an independent truth invented by Decapod, a wrong or stale specification surfaces misunderstandings before publication so they can be corrected and revalidated.

## Why is Decapod daemonless and commit-bound?

Every kernel invocation runs, records durable state in `.decapod/` or Git, and exits without leaving a background process running. Because validation receipts are bound to exact commit SHAs, any subsequent code edit or rebase invalidates earlier proof and requires fresh verification on the revised commit. When a required check fails, the agent uses the typed diagnostics to repair the root cause on the same work branch and revalidate rather than marking work done.

## What does metacognition mean in Decapod?

In Decapod, metacognition means operationalized, decision-time self-monitoring stored in repository state rather than anthropomorphic self-awareness. Before changing code, the coding agent checks its plan against recorded intent, project rules, the embedded Constitution, and living specifications so uncertainty stays visible instead of being guessed away. See [Intent](intent.md), [Closed-Loop Metacognitive Governance](convergence.md), and [Mental Model](../mental-model.md).
