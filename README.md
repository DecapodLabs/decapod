<p align="center">
  <img src="assets/showcase/mascot.svg" alt="Decapod kawaii crab mascot" width="136" />
</p>

<h1 align="center">Decapod</h1>

<p align="center">
  <strong>Keep AI coding agents aligned with your repository — and prove every commit before a PR opens.</strong><br />
  <strong>Humans do not interface with Decapod. Decapod is an agent interface</strong> — an industrial-grade governance kernel and control-plane driver operated autonomously by coding agents.
</p>

<p align="center">
  Works with Cursor, Claude Code, Codex, Amp, Pi, Antigravity, Grok, and custom coding agents.<br />
  Keep your harness. Govern the work.
</p>

<p align="center">
  <a href="https://github.com/DecapodLabs/decapod"><img alt="Decapod: governed" src="assets/badge/decapod-governed.svg"></a>
  <a href="https://github.com/DecapodLabs/decapod/actions"><img alt="CI" src="https://github.com/DecapodLabs/decapod/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://crates.io/crates/decapod"><img alt="crates.io" src="https://img.shields.io/crates/v/decapod.svg"></a>
  <a href="https://github.com/DecapodLabs/decapod/blob/master/LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
  <a href="assets/constitution.json#L5"><img alt="Constitution: core/DECAPOD" src="https://img.shields.io/badge/Constitution-core%2FDECAPOD-0A66C2"></a>
  <a href="https://decapodlabs.github.io/accountable-agentic-execution/"><img alt="Research" src="https://img.shields.io/badge/Research-Accountable%20Agentic%20Execution-blueviolet"></a>
</p>

<p align="center">
  <a href="https://decapodlabs.ai/">Decapod Labs</a> · <a href="https://decapodlabs.ai/docs/decapod/">Documentation</a> · <a href="docs/conformance/empirical-assurance-report-2704.md">Empirical Assurance Report</a> · <a href="https://github.com/sponsors/DecapodLabs">Sponsor DecapodLabs</a>
</p>

## Get started

**Agent governance is about judgment.** Decapod gives your coding agent sensible defaults so it works within your project's intent, constraints, and evidence requirements. You never run Decapod subcommands on the CLI: install the binary once, tell your coding agent `"use decapod in this repo"`, and keep prompting with the agent, harness, and model you already prefer.

```sh
brew install DecapodLabs/tap/decapod
```

Open your preferred coding agent in the project repository and paste:

```text
initialize and use decapod in this repo
```

[Documentation](https://decapodlabs.ai/docs/decapod/) · [Common Questions](docs/book/src/concepts/faq.md)

<p align="center">
  <a href="assets/showcase/generated/decapod-showcase.mp4"><img src="assets/showcase/generated/decapod-showcase.gif" alt="Decapod governance kernel: persistent state, enforced boundaries, and commit-bound proof." width="760"></a>
</p>

Coding agents write code quickly, but requirements, design constraints, task ownership, and failed test state disappear whenever a session resets or another agent takes over. Decapod keeps all of that inside your repository: your agent checks project intent before editing files, works in an isolated Git worktree, runs your real validation checks against the exact candidate commit, and leaves inspectable proof before opening a pull request.

Under the hood, Decapod is a daemonless, local-first **metacognitive governance kernel**. You express desired outcomes and exercise human judgment on what ships; your coding agent drives the kernel autonomously at decision, workspace, and validation boundaries while Decapod tracks what each change must satisfy, enforces scope and custody boundaries, invalidates stale receipts after edits, and carries unresolved obligations forward across handoffs.

### Everyday prompts

Once Decapod is installed, you interact through ordinary prompts to your coding agent rather than learning a CLI:

- **`"use decapod in this repo"`** — Inspects the repository read-only, preserves existing project rules, initializes or resumes `.decapod/`, and binds the agent to your repository's governance contract.
- **`"what can Decapod do in this repo?"`** — Summarizes active project rules, validation requirements, and verified capabilities available in this repository without changing any files.
- **`"configure Decapod to respect [project constraint]"`** — Proposes and records a concrete project rule or protected boundary in `.decapod/config.toml` or `.decapod/OVERRIDE.md` for your review.
- **`"show me what was verified and what remains"`** — Reports which checks actually passed on the exact current commit, which receipts are stale, and which obligations or failures remain unresolved.
- **`"continue this work with my other agent"`** — Prepares a clean handoff so a replacement coding agent can pick up the recorded intent, constraints, decisions, and unfinished checks without replaying your chat history.
- **`"if a capability is missing, prepare a reproducible GitHub issue for my review"`** — Drafts a redacted, reproducible issue describing the gap without exposing private code or secrets, leaving publication up to you.

When a requirement is genuinely ambiguous, a decision crosses a protected boundary, or a policy change requires human authority, the agent pauses and asks for your judgment rather than guessing or overriding safeguards.

### How onboarding works

Your coding agent handles repository setup and all Decapod kernel operations automatically: it inspects the repository read-only, reconciles and preserves existing Markdown project instructions and authority (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `.cursorrules`, and local rules) rather than overwriting them, initializes `.decapod/` when needed without reinitializing existing governed clones, and invokes the kernel at decision, workspace, and validation boundaries. You inspect committed outcomes in Git, pull requests, living specs, `.decapod/governance.json`, or [Darkmatter](https://decapodlabs.ai/darkmatter/).

Homebrew installs prebuilt native binaries for Apple Silicon and Intel macOS as well as ARM64 and x86-64 Linux via [`DecapodLabs/homebrew-tap`](https://github.com/DecapodLabs/homebrew-tap) with no Rust toolchain required. Decapod is MIT-licensed, free, local-first open-source software: default local mode (`backend = "local"`) runs offline with no account, no purchase, and no background telemetry or cloud transmission. Network communication occurs only when you explicitly enable a hosted backend (such as Darkmatter) or remote CI preflights.

Alternative package managers:

- **Cargo:** `cargo binstall decapod` (prebuilt binary) or `cargo install decapod --locked` (from source)
- **Nix:** `nix profile install github:DecapodLabs/decapod`
- **Darkmatter (optional human inspection & team workspace):** `brew install decapodlabs/tap/darkmatter && darkmatter`

### Personal Memoria vs. shared project knowledge

Decapod keeps personal knowledge and shared repository state cleanly separated:

- **Personal Memoria** is persistent, user-owned knowledge — your coding preferences, style habits, and cross-project lessons — stored strictly under your own control outside project repositories. It is never silently copied into a repository and never acts as repository authority or verification proof.
- **Shared project knowledge** lives with the repository (`.decapod/memoria/`, living specs, decisions, and `.decapod/governance.json`, or optional Darkmatter for multi-machine teams) so concurrent agents and teammates coordinate from the same project truth.

### Coordinated parallel work & minimal overrides

- **Custody & worktree isolation:** Parallel agents claim scoped task leases, surface scope overlaps before editing, and work in isolated Git worktrees so concurrent changes never collide on uncommitted files or mutate `main`/`master` (see [Multi-Agent Workflow](docs/book/src/workflows/multi-agent.md)).
- **Minimal project-specific overrides:** Keep `.decapod/OVERRIDE.md` short and focused strictly on genuine project-specific constraints rather than duplicating the embedded Constitution or pasting sprawling instruction blobs.

## What Decapod governs

| Concern | What stays with the project |
| --- | --- |
| Intent | Specs and scoped plans describing purpose, expected behavior, and boundaries |
| Decisions | Engineering decisions, their context, and relevant source references |
| Ownership | Task claims, overlap checks, and isolated workspaces for parallel work |
| Rules | A shared Constitution and project-specific overrides |
| Completion | Configured checks, validation results, and the evidence required for acceptance |
| Continuity | Plans, work history, and unresolved validation state for the next agent |

**Bounded** means the work has explicit scope, constraints, and ownership.

**Convergent** means progress is checked against recorded intent, with unmet requirements carried forward until resolved.

**Proof-backed** means completion is supported by recorded evidence from the project's validation requirements.

## How it works

### 1. Establish intent

Project specs describe the system's purpose, architecture, and expected behavior. You state the desired outcome in ordinary language; your coding agent creates a scoped plan before implementation, making the intended change and its boundaries explicit (see [Intent](docs/book/src/concepts/intent.md)).

### 2. Execute with context

The agent retrieves relevant guidance with source references, follows the Constitution and project overrides, and records decisions as it works.

Parallel agents claim separate tasks, check for overlap, and work in isolated Git worktrees. Ownership stays explicit as work moves between contributors.

### 3. Validate the change

The agent invokes Decapod's configured validation workflow, binding the results to the exact candidate commit. Failed checks and missing required evidence keep completion unresolved.

The agent uses those diagnostics to repair outstanding requirements and revalidate. What has been verified remains available for human inspection in Git and Darkmatter.

### 4. Continue or hand off

Another agent can continue the same work using the recorded plan, decisions, task ownership, and validation state. Unfinished obligations survive the session that created them.

Your existing project tools, tracker, CI, and pull request process remain part of the workflow.

#### The right to leave

> Changing AI providers should leave your team able to recover the goal, the rules, the decisions and the evidence behind the work.

That principle applies to Decapod Labs itself: your originating intent, constraints, decisions, living specifications, and validation receipts live as plain committed files in your Git repository, not inside a vendor chat window or proprietary control plane. You can switch coding agents mid-task — or stop using Decapod altogether — and still inspect the committed record directly. See [BYOA & Interoperability](docs/book/src/concepts/interoperability.md), [Clean-Clone Continuity](docs/book/src/workflows/clean-clone-continuity.md), and [The right to leave](https://decapodlabs.ai/#right-to-leave).

## Architecture

Decapod is a **Rust CLI and structured RPC kernel** driven by coding agents. Each agent invocation runs, returns its result, and exits. It is local-first and daemonless.

State lives with the project:

```text
.decapod/
├── governance.json       # Plans, work history, claims, validation results
├── managed/specs/        # Purpose, architecture, expected behavior
├── workspaces/           # Isolated task checkouts
├── config.toml           # Project and validation settings
└── OVERRIDE.md           # Project-specific engineering guidance
```

Validation runs locally by default, with optional remote Buildkite or GitHub Actions preflight. The configured checks and recorded evidence define what Decapod can recognize as verified completion.

[Governed execution architecture](docs/architecture/governed-execution.md) · [Intent](docs/book/src/concepts/intent.md) · [BYOA & interoperability](docs/book/src/concepts/interoperability.md) · [Multi-agent concurrency](docs/book/src/workflows/multi-agent.md) · [Common Questions](docs/book/src/concepts/faq.md) · [Configuration reference](docs/book/src/reference/config-toml.md)

Both `backend = "local"` (sibling `<project>.decapod` Git-native Memoria sidecar + host-local `witnesses.db`, with verified lift-and-shift migration for existing `.decapod/data/decapod.db` repos) and `backend = "darkmatter"` (shared live task custody through Dactyl, subject to verified repository access) remain repo-native: specs, plans, claims, worktrees, and Git proof live with the repository.

## The Constitution (Reference Layer)

Decapod includes a global, embedded engineering Constitution (architecture, security, testing, research, and software-business golden paths) that agents consult inside the governed loop—not as a per-project instruction blob, and not as a substitute for validation proof. It is community-contributable through pull requests.

`.decapod/OVERRIDE.md` adds project-specific instructions. The repository carries the shared rules and local requirements together, giving every agent the same starting point.

Conflicts that require a decision remain visible so they can be resolved explicitly and preserved for subsequent work.

## Documentation and research

[Documentation](https://decapodlabs.ai/docs/decapod/) · [Common Questions](docs/book/src/concepts/faq.md) · [Empirical assurance report](docs/conformance/empirical-assurance-report-2704.md) · [Agent API](docs/agent/api-index.md) · [Product Field Guide](docs/agent/product-field-guide.md) · [Agent contract](AGENTS.md)

[Research paper](https://github.com/DecapodLabs/accountable-agentic-execution/blob/main/paper/Accountable_Agentic_Execution.pdf) · [Research site](https://decapodlabs.github.io/accountable-agentic-execution/)

## Badge

Initialized repositories enable a version-pinned Decapod badge in `README.md` by default (`[init].readme_badge = true` in `.decapod/config.toml`; set `readme_badge = false` to opt out):

```markdown
[![🦀 Decapod](https://img.shields.io/badge/🦀%20Decapod-v0.201.2-dc2626)](https://github.com/DecapodLabs/decapod)
```

For a self-hosted static badge without external badge services, link [`assets/badge/decapod-governed.svg`](assets/badge/decapod-governed.svg):

```markdown
[![Decapod: governed](https://raw.githubusercontent.com/DecapodLabs/decapod/master/assets/badge/decapod-governed.svg)](https://github.com/DecapodLabs/decapod)
```

## Contributing

Bug reports, reproducible failure cases, documentation fixes, and pull requests are welcome.

See the contributing guide for the development workflow and the security policy for reporting vulnerabilities.

[Contributing guide](CONTRIBUTING.md) · [Security](SECURITY.md) · [Issues](https://github.com/DecapodLabs/decapod/issues)

## License

[MIT](LICENSE)
