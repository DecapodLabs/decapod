# Mental Model

**Humans do not interface with Decapod. Decapod is an agent interface** — a metacognitive governance substrate for coding agents. The coding agent reasons about the task and chooses what to try next. The kernel answers bounded questions about the repository’s rules, current state, and evidence.

Humans express engineering intent and judgment through the coding agent they already use (Codex, Claude Code, Cursor, Antigravity, or another agent client) and inspect committed outcomes in Git, pull requests, or [Darkmatter](https://decapodlabs.ai/darkmatter/). **The coding agent invokes Decapod** through its CLI or Decapod-specific structured RPC interface whenever work crosses a custody, decision, boundary, or proof transition.

Each invocation ends without leaving a resident daemon. The repository, specifically `.decapod/` and Git history, preserves governance state. One engineering task can span processes, models, sessions, and agent tools without losing its recorded constraints or unresolved obligations. See [Intent](concepts/intent.md) for the canonical definition of intent-first engineering.

## How project knowledge accumulates

Tell your agent, “Only people with an explicit grant can read this repository.” As the agent works, it records the rule in the project specification, changes the access check, and runs a test for a member without a grant. A later agent can trace the rule to the implementation and see which revision passed that test. If the rule changes, the next revision needs fresh evidence.

These relationships form as part of ordinary engineering work. Agents that use the repository’s Decapod contract can consult the same record without a separate skill pack for each agent. In [Darkmatter](https://decapodlabs.ai/darkmatter/), you can inspect the change and the checks recorded for it.

## The Kernel Analogy

```text
Human (outcome, constraints, and reserved decisions — never runs Decapod CLI)
  │
  ▼
Coding Agent (user space: reads code, plans, edits, runs tests, drives Decapod)
  │  Agent-facing CLI & Structured RPC
  ▼
Decapod Kernel (ephemeral control plane: custody, orientation, policy, validation)
  │
  ▼
Repository (`.decapod/` + Git: plans, specs, claims, worktrees, checkpoints, proof)
```

- **Resources:** Decapod manages task claims and lease generations, isolated Git worktrees and optional containers, and normalized governance records (`.decapod/governance.json`).
- **Interface:** Coding agents invoke Decapod through its agent CLI or Decapod-specific structured RPC interface to acquire state, test proposed scopes, and validate candidates.
- **Isolation:** Each claimed task works on its own worktree branch, keeping the root checkout (`master`/`main`) clean and preventing uncommitted file collisions between parallel agents.
- **Continuity:** When a second agent resumes the work, or when a human inspects a PR, plans, living specifications, trajectory checks, and validation receipts live in repository state rather than a vanished chat transcript.

## The metacognitive decision-time loop

Consider a release exception granted for one commit. The agent can recover the earlier decision, check which scope and revision it covered, and determine what still needs evidence. The exception explains the earlier release. The current policy governs the next one.

When a required check fails, the agent inspects the result and chooses how to repair the work. If a tool times out after a write, the agent first checks what actually changed before deciding whether to retry. A new session can continue from those recorded facts.

Coding agents execute these kernel transitions autonomously at **decision and state-transition boundaries**:

1. **Prompt Gate & Contract Ingestion:** Before reading repository files or mutating state, the agent screens untrusted prompt input, ingests current binary contracts, and acquires a custody session.
2. **Custody & Isolation Pressure:** *"I need exclusive ownership and a clean branch before touching files."* The agent claims a scoped task lease, inspects fleet overlaps, and enters an isolated worktree.
3. **Orientation & Reflection Pressure:** *"Before implementing, what constraints, specs, and risks govern this change?"* The agent retrieves orientation context, plan constraints, forbidden paths, living specs, and optional bounded three-round reflection challenges, consulting the embedded [Constitution](concepts/constitution.md) when engineering tradeoffs apply.
4. **Execution & Trajectory Custody:** As the agent works, it updates `.decapod/managed/specs/*`, records inspected/modified files and checks in `.decapod/governance.json`, reviews changed contracts, and binds staged material with a checkpoint before committing.
5. **Validation & Remediation Pressure:** *"Does the exact candidate commit pass all required gates against the accepted target?"* The agent invokes exact-commit validation. If validation fails, the kernel returns typed error codes and recovery guidance rather than marking work done. The agent repairs the root cause on the work branch, checkpoints and commits the revision, and revalidates the exact new commit.
6. **Publication Pressure:** Only when required gates and proof pass for the exact candidate does the work advance to publication and verified task completion.

```text
prompt gate → claim & isolate → orient & reflect → implement & record trajectory
      → checkpoint & commit → validate exact commit
      → [if failed: repair → checkpoint & commit → revalidate exact commit]
      → publish & mark done
```

## Epistemic Custody

A central invariant in Decapod is **Epistemic Custody**: preserving the falsifiable chain between the human's original intent, the context and constraints retrieved before inference, the assumptions and unresolved obligations carried during execution, and the exact-commit proof required for completion (see [Artifact Reference](reference/artifacts.md) and [Governance Artifact Inventory](reference/governance-artifacts.md)).

## What Decapod does not guarantee

Clear boundaries keep governance trustworthy:

- **No always-on daemon or shell interception:** Decapod cannot force an arbitrary agent client to call it, nor can it intercept direct `git` or filesystem edits made outside Decapod's CLI/RPC boundaries.
- **No automatic merge arbitration:** Parallel worktrees isolate uncommitted work, but if two agents edit the same lines in separate branches, standard Git merge conflict resolution, code review, and re-validation still apply.
- **No self-certifying testimony or stale proof reuse:** Reading the Constitution, writing a living spec, or declaring a check `"passed"` in trajectory input is never validation proof. Editing code or rebasing invalidates prior proof; validation must pass on the exact revised commit.
- **No unverified Cloud authority:** In `backend = "darkmatter"` mode, `DECAPOD_AGENT_ID` is a cooperative coordination label, not cryptographic authorization; the hosted service independently authorizes repository access on every request.
