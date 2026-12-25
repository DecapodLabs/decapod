# Common Questions

Answers to common questions about operationalized AI metacognition, living specs, validation gates, enforcement boundaries, and Decapod Local vs Cloud.

## What does metacognition mean in Decapod?

In Decapod, metacognition means operationalized, decision-time self-monitoring stored in repository state rather than model-weight introspection or anthropomorphic self-awareness. Before mutating code, a coding agent queries Decapod (`decapod infer orientation`, `decapod govern plan reflect`, the embedded Constitution, and `.decapod/managed/specs/*`) to test whether its plan matches recorded intent, respects boundaries, and preserves unresolved uncertainty. During and after execution, trajectory custody and `decapod validate` check the agent's claims against independent, exact-commit evidence so misunderstandings surface and get corrected before publication. See [Closed-Loop Metacognitive Governance](convergence.md) and [Mental Model](../mental-model.md).

## How should I install and upgrade Decapod?

Install Decapod with Homebrew via `brew install DecapodLabs/tap/decapod` (and upgrade with `brew upgrade DecapodLabs/tap/decapod`), then open your preferred coding agent in your repository and paste `use decapod in this repo`. Your coding agent inspects the repository (`decapod onboarding --format json`), preserves existing project instructions and authority, and handles setup automatically. Homebrew distributes prebuilt native binaries for Apple Silicon and Intel macOS as well as ARM64 and x86-64 Linux via [`DecapodLabs/homebrew-tap`](https://github.com/DecapodLabs/homebrew-tap), with no Rust toolchain required. Cargo (`cargo binstall decapod` or `cargo install decapod --locked`) and Nix (`nix profile install github:DecapodLabs/decapod`) remain supported secondary alternatives. See [Quickstart](../quickstart.md#1-installation-human).

## Why does Decapod not write my specifications?

The agent interprets the request and repository, so the agent authors the semantic claims. Decapod requires, validates, and may refresh supported projections of those claims.

## Why are living specifications required?

They move the agent's interpretation out of transient model context and into a durable, reviewable repository artifact.

## Why can specifications be wrong?

They record an agent interpretation, not an independent truth invented by Decapod. Validation makes a misunderstanding visible before publication so it can be corrected.

## Can a green validation result prove the agent built what I meant?

Only to the extent that the configured checks express the relevant requirement. Decapod can demonstrate which checks actually ran against the exact source, under which accepted policy. If the agent misunderstood a request and authored tests for the wrong behavior, passing those tests does not establish fidelity to the human's intended meaning. The intent-reconciliation view explicitly reports semantic alignment as `not_proven`. [Closed-loop governance](convergence.md) explains the distinction.

## Does an APPROVED plan prove a human approved it?

No. It is a governed state transition for the recorded plan, and its current CLI contract does not independently authenticate a human identity. A separate human decision or approval must be backed by the relevant trusted authority. Creating a PR does not prove admission or merge.

## Can Decapod physically prevent every agent file write?

No. It rejects unsupported operations through its own interface and can block governed publication. An unrestricted agent may edit files or invoke Git outside that interface. Enforcing all host operations requires controls at the actual host, operating-system, and repository boundaries. The [enforcement map](convergence.md#where-enforcement-actually-lives) identifies the distinction.

## Why does validation block publication?

Publication is a governed state transition. It remains blocked while required invariants or evidence are unsatisfied.

## Why are governance artifacts committed?

Plans, claims, trajectories, validation receipts, and related evidence must remain available to reviewers, CI, and later agents after the original process ends.

## Why does durable state live in the repository?

The repository already provides shared custody and history. Keeping governed state with the work allows execution to continue across processes, models, agent clients, and Decapod invocations.

## Why is Decapod daemonless?

Agents invoke it when governance is needed. No background process is required because the repository, not process memory, is the durable execution surface.

## Why can one task span many invocations?

Each CLI or RPC call is ephemeral. The task continues through durable repository state until validation, publication, and proof requirements are satisfied.

## Why should an agent continue after a recoverable validation failure?

Failure means a required condition is still unsatisfied. The agent should follow the supported remediation, update the affected artifact, revalidate, and continue toward publication.

## How is Decapod different from an agent?

The agent interprets and performs the work. Decapod governs accepted work and validates the conditions around it.

## How is it different from an orchestrator?

An orchestrator schedules or coordinates execution. Decapod defines and enforces repository-native governance boundaries; it does not replace the runtime that executes the agent.

## How is it different from a task tracker?

Trackers organize work. Decapod governs accepted work at the execution layer. GitHub Issues, Jira, Linear, or another tracker may remain the organizational system of record.

## What does convergence mean?

The agent preserves accepted intent, stays within explicit boundaries, maintains durable state, responds to validation, remediates supported failures, and produces evidence before completion.

## What does proof-backed completion establish?

It establishes that required checks ran against identified repository state, produced the required evidence, and permitted the governed completion or publication transition.

## How do Decapod Local and Darkmatter differ?

**Decapod State** (`repo.backend = "state"`, default for new free installations) is free, offline, and Git-native (`<repo>.decapod` sidecar with zero local `decapod.db`), requiring no account; legacy SQLite (`repo.backend = "local"`) remains available for existing repos and explicit opt-in. **Darkmatter** (`repo.backend = "darkmatter"`) provides Pro hosted repository-bound task custody and team coordination for organizations and repositories enrolled and managed through [Darkmatter](https://decapodlabs.ai/darkmatter/). See [Cloud project routing](../reference/cloud-projects.md) and [Darkmatter sign-in and task access](../reference/propodus.md) for the exact runtime boundary.

## How do teams manage Darkmatter subscriptions and repository access?

Organization owners and admins set up teams, billing, and per-repository GitHub handle authorization in [Darkmatter](https://decapodlabs.ai/darkmatter/). After the administrator commits the repository's Cloud configuration, each teammate clones it and gives their coding agent an engineering objective. The agent continues with the verified GitHub session, presenting sign-in if needed. The service authorizes every repository read and write. Pricing, access rosters, and billing authority stay outside `.decapod/config.toml`.
