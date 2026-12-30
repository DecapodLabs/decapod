# Single-Agent & Handoff Workflow

Even with a single engineer driving the work, Decapod prevents context loss, silent scope drift, and unverified completion claims across agent handoffs.

> **Human/agent boundary:** Humans do not run Decapod CLI commands. You state the desired outcome to your coding agent and inspect committed results in Git, pull requests, or Darkmatter. Your coding agent drives Decapod autonomously at every custody, orientation, checkpoint, and validation boundary.

It also lets you switch coding agents mid-task without losing recorded constraints or proof state (see [Agent-First Architecture](../concepts/agent-first.md), [BYOA & Interoperability](../concepts/interoperability.md), and [Clean-Clone Continuity](clean-clone-continuity.md)).

## The Decision-Time Loop

You describe the goal in ordinary language to your preferred coding agent. The coding agent drives Decapod autonomously at decision and state boundaries:

1. **Prompt Gate & Session Custody:** Before reading repository files or making edits, the agent evaluates the prompt safety gate, ingests current kernel contracts, and acquires a custody session.
2. **Task Claim & Workspace Isolation:** The agent claims a scoped task with an explicit lease and provisions an isolated Git worktree (`agent/<agent-id>/<task-id>-<topic>`) so `main`/`master` remains untouched.
3. **Orientation & Bounded Reflection:** Before editing source files, the agent resolves task constraints, living specs, plan state, and optional bounded reflection challenges, consulting the embedded [Constitution](../concepts/constitution.md) when engineering tradeoffs apply.
4. **Implementation, Trajectory & Checkpoint:** Inside the isolated worktree, the agent updates code, tests, and living specs (`.decapod/managed/specs/*`), records trajectory observations and spec reviews, and binds staged material with a governance checkpoint in `.decapod/governance.json` before committing.
5. **Exact-Commit Validation & Failure Recovery:** The agent runs Decapod's validation gate against the exact committed `HEAD` and accepted target branch.
6. **Publication & Completion:** Only after required gates pass for the exact candidate commit does the agent publish the work branch, open a PR, and mark the task verified.

For the exact machine-facing command contracts used by agents, see the [CLI Reference](../reference/cli.md).

## Concrete journey: switching between two agents on one repo

You start a bugfix in **Cursor** or **Codex**, stop midway, and open **Claude Code** or **Antigravity** to finish and validate it:

1. **Agent A leaves durable state:** Agent A recorded the plan and originating intent, claimed the task, worked in an isolated worktree, committed its work-in-progress with recorded check status, and yielded or handed off the task. Unresolved obligations and checkpoints remain in `.decapod/governance.json` and `.decapod/managed/specs/*`.
2. **You open Agent B with zero recap:** Tell Agent B to continue the task. Agent B acquires its own custody session, claims or accepts the handoff, and reads the committed task state, governance artifacts, and orientation context directly from the repository.
3. **Fresh proof on the final commit:** Agent B inherits the exact scope, prior commits, and remaining proof gaps without asking you to re-explain the project, and it must earn fresh exact-commit validation on its own final commit before opening a PR.

## Concrete journey: recovering from failed verification

When exact-commit validation fails on a candidate commit:

1. **No silent completion or gate bypass:** Validation exits nonzero and returns typed error codes and recovery guidance to the agent (see [Proof & Validation](../concepts/proof.md) and [Error Handling](../reference/errors.md)).
2. **Repair on the same work branch:** The agent inspects the failure, repairs the code, spec, or governance artifact inside the claimed worktree, refreshes generated spec projections if needed, and records a new trajectory entry and checkpoint before committing the fix.
3. **Recheck the exact revised commit:** Prior proof from before the edit is stale. The agent revalidates against the new `HEAD` commit and accepted target, publishing only after the revised commit passes.
