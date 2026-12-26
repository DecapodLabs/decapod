<div class="decapod-docs-hero">
  <div class="decapod-docs-hero-copy">
    <div class="decapod-docs-kicker">DECAPOD DOCUMENTATION</div>
    <h1>PROOF-GATED WORK FOR <em class="decapod-docs-metacognition">CODING AGENTS.</em></h1>
    <p>Tell your coding agent what to build. Decapod keeps project rules, task ownership, isolated Git worktrees, and exact-commit verification inside your repository, powered by a <strong>local-first metacognitive governance kernel</strong> that you can inspect locally or across teams in Darkmatter.</p>
    <div class="decapod-docs-actions">
      <a class="decapod-docs-btn primary" href="quickstart.html">Start in your repo <span aria-hidden="true">→</span></a>
      <a class="decapod-docs-btn secondary" href="introduction.html">Architecture overview <span aria-hidden="true">→</span></a>
    </div>
  </div>
  <img class="decapod-docs-mascot" src="https://decapodlabs.ai/assets/mascot.svg" width="520" height="440" alt="Decapod crab mascot" loading="eager">
</div>

## Choose your path

<div class="decapod-docs-grid">
  <a class="decapod-docs-tile tile-orange" href="quickstart.html">
    <span class="tile-mark" aria-hidden="true">01</span>
    <strong>Start locally with your agent</strong>
    <span>Install Decapod with Homebrew, paste <code>use decapod in this repo</code> into your coding agent, and let it handle setup, worktrees, and exact-commit validation.</span>
  </a>
  <a class="decapod-docs-tile tile-cream" href="reference/propodus.html">
    <span class="tile-mark" aria-hidden="true">02</span>
    <strong>Coordinate a team with Darkmatter</strong>
    <span>Share live task custody, repository-bound sessions, and organization seat controls across contributors on separate machines.</span>
  </a>
  <a class="decapod-docs-tile tile-ink" href="https://decapodlabs.ai/proof.html">
    <span class="tile-mark" aria-hidden="true">03</span>
    <strong>Inspect recorded proof</strong>
    <span>Review observed autonomous validation runs, stale-evidence invalidation, and exact-commit gate receipts before publication.</span>
  </a>
</div>

<section class="decapod-metacog-callout" aria-labelledby="decapod-why-metacognition">
  <div class="decapod-metacog-kicker">METACOGNITION FOR CODING AGENTS</div>
  <h2 id="decapod-why-metacognition">Why Metacognition?</h2>
  <p>Code generation is fast, while keeping autonomous work aligned across sessions and agent tools is hard. Decapod puts agentic metacognition into explicit, repo-native calls: <code>decapod infer orientation</code>, <code>decapod govern plan reflect</code>, the embedded Constitution, agent-authored living specifications, trajectory custody, and exact-commit <code>decapod validate</code> gates. Codex, Claude Code, Cursor, Antigravity, and custom agent clients check assumptions before changing files and verify evidence before shipping.</p>
  <div class="decapod-metacog-links">
    <a href="concepts/convergence.html">Closed-Loop Metacognitive Governance <span aria-hidden="true">→</span></a>
    <a href="mental-model.html">Mental Model <span aria-hidden="true">→</span></a>
  </div>
</section>

<section class="decapod-docs-offerings" aria-labelledby="decapod-offerings-heading">
  <div class="decapod-offerings-head">
    <div>
      <div class="decapod-offerings-kicker">DEPLOYMENT OFFERINGS</div>
      <h2 id="decapod-offerings-heading">Decapod Local &amp; Darkmatter</h2>
    </div>
  </div>
  <div class="decapod-offerings-grid">
    <article class="decapod-offering-card offering-local">
      <div class="decapod-offering-meta">
        <h3>Decapod Local</h3>
        <span class="decapod-offering-badge badge-free">Free · Offline · No signup</span>
      </div>
      <p>One engineer can use Decapod locally for free with multiple coding agents. New installations default to Git-native <code>backend = "state"</code> (sibling <code>&lt;repo&gt;.decapod</code> sidecar, zero local SQLite <code>decapod.db</code>). No account or hosted service is required.</p>
      <ul class="decapod-offering-points">
        <li>Default <code>backend = "state"</code> (agent-initialized, Git-native sidecar, no account required; legacy <code>--backend local</code> opt-in preserved)</li>
        <li>Embedded Constitution, governed plans, isolated worktrees, and proof gates</li>
      </ul>
      <a class="decapod-offering-action" href="quickstart.html">Start locally <span aria-hidden="true">↗</span></a>
    </article>
    <article class="decapod-offering-card offering-cloud">
      <div class="decapod-offering-meta">
        <h3>Darkmatter<br><span class="decapod-offering-tagline">Know your software.</span></h3>
        <span class="decapod-offering-badge badge-cloud">Team Workspace · Hosted custody</span>
      </div>
      <p>Choose paid team sharing when several people and their agents need the same repository record. Darkmatter manages access for repositories using <code>backend = "darkmatter"</code>.</p>
      <ul class="decapod-offering-points">
        <li>Shared repository custody (<code>backend = "darkmatter"</code>)</li>
        <li>Manage seats, repo enrollment, billing, and access policies in <a href="https://decapodlabs.ai/darkmatter/">Darkmatter</a></li>
      </ul>
      <div class="decapod-offering-actions">
        <a class="decapod-offering-action" href="reference/cloud-projects.html">Darkmatter project docs <span aria-hidden="true">→</span></a>
        <a class="decapod-offering-action secondary" href="https://decapodlabs.ai/darkmatter/">Explore a codebase in Darkmatter <span aria-hidden="true">↗</span></a>
      </div>
    </article>
  </div>
</section>

## Quick install

Install Decapod with Homebrew (prebuilt native binaries for Apple Silicon and Intel macOS and ARM64 and x86-64 Linux via [`DecapodLabs/homebrew-tap`](https://github.com/DecapodLabs/homebrew-tap), with no Rust toolchain required):

```sh
brew install DecapodLabs/tap/decapod
```

Open your preferred coding agent in the project repository and paste:

```text
use decapod in this repo
```

Your coding agent inspects the repository (`decapod onboarding --format json`), preserves existing project instructions and authority, initializes `.decapod/` when needed, and operates Decapod at decision, workspace, and validation boundaries.

Alternative package managers:

- **Cargo:** `cargo binstall decapod` (prebuilt binary) or `cargo install decapod --locked` (from source)
- **Nix:** `nix profile install github:DecapodLabs/decapod`

See [Quickstart](quickstart.md) for prerequisites, agent boundary details, and your first governed result walkthrough.

## Core documentation

- **[Quickstart & First Governed Result](quickstart.md):** Install with Homebrew, prompt your coding agent, and follow a complete candidate commit from claim through validation.
- **[Mental Model](mental-model.md):** How the Human → Agent → Kernel → Repository boundary works and what Decapod does not guarantee.
- **[Proof & Verification Gates](concepts/proof.md):** Exact-commit receipts, stale-evidence invalidation, and failure recovery.
- **[Single-Agent & Handoff Workflow](workflows/single-agent.md):** Switch coding agents mid-task without stranding context.
- **[Concurrent Multi-Agent Workflow](workflows/multi-agent.md):** Coordinate parallel work with leases, `todo fleet`, and isolated worktrees.
- **[CLI Reference](reference/cli.md)** & **[Configuration](configuration.md):** Command contracts, `.decapod/config.toml`, and legacy upgrade behavior.
- **[Contributing](contributing.md)** & **[Sponsor DecapodLabs](https://github.com/sponsors/DecapodLabs):** Contribute code or documentation, or optionally sponsor ongoing maintenance.
