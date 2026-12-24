# Contributing to Decapod

Keep each change focused, explain the behavior it should improve, and include
evidence reviewers can inspect. Your coding agent handles the governed workflow;
you describe the change, then review and merge the PR.

## Non-Negotiable PR Rules

Every PR needs a clear account of:

- **Intent**: What is changing and why.
- **Behavior / contract impact**: Which invariant, CLI/RPC contract, or workflow behavior is affected.
- **Proof added**: The tests, gates, or recorded validation evidence supporting the change.

## Local Dev & Tooling

Use Rust for runtime code (`src/decapod/` and `src/main.rs`) and deterministic
project tooling. Start with the [Quickstart](quickstart.md), then describe your
contribution to your coding agent.

Cargo and Nix are supported for local builds and tests (with Cargo aliases in
`.cargo/config.toml` and build configuration in `.config/build/`):

```bash
# Build the decapod binary
cargo build

# Run targeted or full tests
cargo test

# Format check and lint
cargo fmt --check
```

### Nix Development Shell

If you are using Nix, enter a reproducible development shell or build the
package directly (see [Nix Packaging](reference/nix.md) for platform and
Cachix details):

```bash
nix develop
nix build
```

---

## Before You Open a PR

Before submitting a PR, ensure Decapod's governance gates and CI expectations
are satisfied:

- Claim a task and work in an isolated worktree via `decapod workspace ensure`; leave `master` unchanged.
- Update the relevant authored living specifications (`.decapod/managed/specs/*`) inside the claimed worktree alongside code changes.
- Record governance artifacts and an exact-material checkpoint for every authored commit.
- Run `decapod validate` and confirm it passes for the exact candidate commit against `master` before opening the PR.

See the root [CONTRIBUTING.md](https://github.com/DecapodLabs/decapod/blob/master/CONTRIBUTING.md)
and [Governance Artifact Inventory](reference/governance-artifacts.md) for full
policy details.

### GitHub Workflow Permissions

> [!IMPORTANT]
> **GitHub Workflow Permissions (`workflow` scope)**
>
> If you are contributing changes that trigger GitHub Actions workflows or edit files under `.github/workflows/`, your Personal Access Token (PAT) must have the `workflow` scope.
>
> To verify if your token has the appropriate permission level, run:
> ```bash
> curl -I -H "Authorization: Bearer YOUR_GITHUB_TOKEN" https://api.github.com/user
> ```
> Inspect the **`X-OAuth-Scopes`** header in the response. It must contain the `workflow` scope (for example: `X-OAuth-Scopes: repo, workflow`).

## Supporting Decapod

If Decapod helps your team ship more reliably, you can optionally support
ongoing maintenance via
[GitHub Sponsors (DecapodLabs)](https://github.com/sponsors/DecapodLabs).
