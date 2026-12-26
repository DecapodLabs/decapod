<p align="center">
  <img src="assets/showcase/mascot.svg" alt="Decapod kawaii crab mascot" width="136" />
</p>

<h1 align="center">Decapod</h1>

<p align="center">
  <strong>Keep AI coding agents aligned with your repository — and prove every commit before a PR opens.</strong><br />
  Shared project intent, isolated task worktrees, and commit-bound checks that stay in Git across every coding agent you use.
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

```sh
brew install DecapodLabs/tap/decapod
```

Open your preferred coding agent in the project repository and paste:

```text
use decapod in this repo
```

[Documentation](https://decapodlabs.ai/docs/decapod/)

<p align="center">
  <a href="assets/showcase/generated/decapod-showcase.mp4"><img src="assets/showcase/generated/decapod-showcase.gif" alt="Decapod governance kernel: persistent state, enforced boundaries, and commit-bound proof." width="760"></a>
</p>

Coding agents write code quickly, but requirements, design constraints, task ownership, and failed test state disappear whenever a session resets or another agent takes over. Decapod keeps all of that inside your repository: your agent checks project intent before editing files, works in an isolated Git worktree, runs your real validation checks against the exact candidate commit, and leaves inspectable proof before opening a pull request.

Under the hood, Decapod is a daemonless, local-first **metacognitive governance kernel**. An agent plans and implements a change while Decapod tracks what that change must satisfy, enforces scope and custody boundaries, invalidates stale receipts after edits, and carries unresolved obligations forward across handoffs.

### How onboarding works

Your coding agent handles repository setup and ordinary Decapod operations: it inspects the repository read-only (`decapod onboarding --format json`), preserves existing project instructions and authority (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, and local rules), initializes `.decapod/` when needed without reinitializing existing governed clones, and operates Decapod at decision, workspace, and validation boundaries.

Homebrew installs prebuilt native binaries for Apple Silicon and Intel macOS as well as ARM64 and x86-64 Linux via [`DecapodLabs/homebrew-tap`](https://github.com/DecapodLabs/homebrew-tap) with no Rust toolchain required. Local mode (`backend = "local"`) is free, unlimited, offline, and requires no account.

Alternative package managers:

- **Cargo:** `cargo binstall decapod` (prebuilt binary) or `cargo install decapod --locked` (from source)
- **Nix:** `nix profile install github:DecapodLabs/decapod` (see the [Nix reference](docs/book/src/reference/nix.md))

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

Project specs describe the system's purpose, architecture, and expected behavior. The agent creates a scoped plan before implementation, making the intended change and its boundaries explicit.

### 2. Execute with context

The agent retrieves relevant guidance with source references, follows the Constitution and project overrides, and records decisions as it works.

Parallel agents can claim separate tasks, check for overlap, and use isolated workspaces. Ownership stays explicit as work moves between contributors.

### 3. Validate the change

Decapod runs the configured validation workflow and associates the results with the current change. Failed checks and missing required evidence keep completion unresolved.

The agent uses those results to address outstanding requirements and validate again. What has been verified remains available for inspection.

### 4. Continue or hand off

Another agent can continue the same work using the recorded plan, decisions, task ownership, and validation state. Unfinished obligations survive the session that created them.

Your existing project tools, tracker, CI, and pull request process remain part of the workflow.

## Architecture

Decapod is a **Rust CLI**. Each invocation runs, returns its result, and exits. It is local-first and daemonless.

State lives with the project:

```text
.decapod/
├── governance.json       # Plans, work history, claims, validation results
├── managed/specs/        # Purpose, architecture, expected behavior
├── workspaces/           # Isolated task checkouts
├── config.toml           # Project and validation settings
└── OVERRIDE.md           # Project-specific engineering guidance
```

Validation runs locally by default, with optional remote Buildkite preflight. The configured checks and recorded evidence define what Decapod can recognize as verified completion.

[Governed execution architecture](docs/architecture/governed-execution.md) · [BYOA & interoperability](docs/book/src/concepts/interoperability.md) · [Multi-agent concurrency](docs/book/src/workflows/multi-agent.md) · [Configuration reference](docs/book/src/reference/config-toml.md)

Both `backend = "local"` (sibling `<project>.decapod` Git-native Memoria sidecar + host-local `witnesses.db`, with verified lift-and-shift ETL via `decapod state migrate` for existing `.decapod/data/decapod.db` repos) and `backend = "darkmatter"` (shared live task custody through Dactyl, subject to verified repository access) remain repo-native: specs, plans, claims, worktrees, and Git proof live with the repository.

For a read-only task page, run `decapod state inspect --format json --limit 50 --offset 0` from the project root. This command leaves uninitialized checkouts alone. Check for `status=ready` and compare the revision across pages before combining results. A page with `complete=false` has partial coverage. Hosted inspection requires explicit `--allow-cloud` and an authorized account. The command never switches to a local database after a hosted error.


## The Constitution (Reference Layer)

Decapod includes a global, embedded engineering Constitution (architecture, security, testing, research, and software-business golden paths) that agents consult inside the governed loop—not as a per-project instruction blob, and not as a substitute for validation proof. It is community-contributable through pull requests.

`.decapod/OVERRIDE.md` adds project-specific instructions. The repository carries the shared rules and local requirements together, giving every agent the same starting point.

Conflicts that require a decision remain visible so they can be resolved explicitly and preserved for subsequent work.

## Documentation and research

[Documentation](https://decapodlabs.ai/docs/decapod/) · [Empirical assurance report](docs/conformance/empirical-assurance-report-2704.md) · [Agent API](docs/agent/api-index.md) · [Product Field Guide](docs/agent/product-field-guide.md) · [Agent contract](AGENTS.md)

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
