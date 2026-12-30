# Multi-Agent Workflow

Coordinate parallel AI coding agents with shared metacognitive custody: scoped task leases, fleet overlap checks, isolated worktrees, and clean handoffs.

> **Human/agent boundary:** Humans do not operate Decapod CLI commands to coordinate agents. Engineers prompt their own coding agents with desired outcomes and review resulting PRs (or inspect shared custody in [Darkmatter](https://decapodlabs.ai/darkmatter/)); each coding agent invokes Decapod autonomously to lease scope, detect overlaps, isolate worktrees, and validate commits.

Decapod supports concurrent work across multiple engineers and multiple coding agents on the same repository, whether two teammates run Codex and Claude Code in parallel or several agent workers handle separate parts of one codebase.

## The Coordination Model: Lease, Isolate, Inspect

Decapod coordinates parallel work through explicit agent custody and isolated filesystems:

1. **Scoped Task Claims & Leases:** Coding agents acquire exclusive or shared task leases with bounded TTLs. Leases expire automatically if abandoned unless renewed by the active agent.
2. **Overlap Inspection:** Before modifying overlapping files or paths, agents inspect active leases, expired claims, and path/scope overlaps across the repository (`tests/unit/core/fleet_coord_tests.rs`).
3. **Worktree & Container Isolation:** Each claimed task runs in its own isolated Git worktree (`agent/<agent-id>/<task-id>-<topic>`), optionally wrapped in Docker when `container_workspaces = true` (see [Workspace Isolation](workspace-isolation.md)).
4. **Explicit Handoffs & Yields:** When passing a task to another engineer's agent or a specialist reviewer, the outgoing agent hands off custody (advancing the lease generation) or yields exclusive lease capacity without archiving the task.

For machine-facing flag and RPC contracts used by agents, see the [CLI Reference](../reference/cli.md).

## Shared Context Without Shared Dirty Trees

While each agent edits files in an isolated worktree, durable project context stays shared:

- **Tasks, scope & governance:** Local task custody lives in the Git-native sidecar store (`backend = "local"`) or the authorized **Darkmatter** service (`backend = "darkmatter"`; see [Cloud project routing](../reference/cloud-projects.md) and [Darkmatter](https://decapodlabs.ai/darkmatter/) for repository enrollment, seat assignments, billing, and teammate access policies), while plans, claims, trajectories, and living specs live in `.decapod/governance.json` and `.decapod/managed/specs/*`.
- **Aptitude & federated knowledge:** Agents can record and retrieve project conventions and procedural observations without polluting working trees.
- **Heartbeats & presence:** Agents record liveness and renew active leases automatically during long-running work.

## Concrete journey: two engineers using different agents in parallel

Suppose Engineer A (using **Claude Code**) works on authentication (`src/auth/`) and Engineer B (using **Codex**) works on CLI formatting (`src/cli/`):

1. **Independent custody & disjoint scope:** Each engineer prompts their coding agent with their desired outcome. Claude Code and Codex acquire distinct actor sessions, inspect active fleet leases, and claim disjoint tasks (`TASK_A` on `src/auth/`, `TASK_B` on `src/cli/`). If Codex attempts to claim `TASK_A` while Claude Code holds an active exclusive lease, the kernel rejects the claim fail-closed.
2. **Isolated worktrees on disk:** Each agent provisions its own worktree and branch. Uncommitted edits, build caches, and test runs never collide on disk.
3. **Explicit overlap coordination:** If Engineer B's task later needs a file Engineer A already claimed, fleet overlap inspection surfaces the conflict. Rather than silently overwriting work, the engineers coordinate via an explicit handoff, sequential ordering, or separate commits.
4. **Recursive correction after an upstream merge:** When Engineer A validates and merges `TASK_A` to `master` first, Engineer B's earlier validation receipt becomes stale relative to the moved target branch. Codex fetches and merges `origin/master` into its worktree, resolves any Git conflicts, updates its checkpoint, and runs fresh exact-commit validation on the merged commit before PR readiness.

## What shared governance does NOT guarantee (Negative Cases)

- **No conflict-free edits to identical files:** If two parallel branches edit the same lines of the same file, Decapod does not magically auto-merge them. Standard Git conflict resolution, human code review, CI, and fresh validation still apply.
- **Conflicting claims:** An active exclusive lease owned by Agent A blocks Agent B from claiming the same task until Agent A hands off, yields, releases, or the lease expires.
- **Expired custody:** Letting a lease window lapse without renewal exposes the claim as expired during fleet inspection and prevents stale custody from blocking progress forever.
- **Stale proof across concurrent merges:** A passing validation run before an upstream `master` move or rebase does not authorize publication; revalidation against the exact current candidate and accepted target is mandatory.
- **Cloud access boundaries:** In `backend = "darkmatter"` mode, parallel engineers on separate machines share live task custody only when the hosted service authorizes each principal for that repository (`repository_denied` or `action_required` halts without falling back to local SQLite).
