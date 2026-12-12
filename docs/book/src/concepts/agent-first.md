# Agent-First Architecture

Decapod's agent-first architecture gives coding agents CLI, structured RPC, and bounded MCP/A2A adapters for metacognitive orientation and commit proof.

The human supplies engineering intent and judgment through their chosen editor or agent client; **the coding agent invokes Decapod** at decision, coordination, and verification boundaries while performing the work. Because the contract lives at the repository boundary rather than inside a vendor-specific runtime, **Codex, Claude Code, Cursor, Antigravity, and custom CLI agents** can operate on the same repository through the same kernel interface (see [BYOA & Interoperability](interoperability.md)).

## Closed-loop execution, proof-backed acceptance

Decapod's agent-facing API turns a rejected boundary or missing obligation into usable feedback for the next iteration. The agent preserves the accepted intent from the original request and subsequent instructions, updates its work, and designs the evidence needed to substantiate the result. This is **closed-loop metacognitive agent governance**.

Validation has a separate role. Required gates execute the agent-developed proof plan under Decapod's governance expectations, bind results to the candidate state, and determine whether the required evidence exists. A well-formed plan or an agent's confidence cannot substitute for executed proof.

[Closed-loop model](convergence.md) · [Error and recovery contract](../reference/errors.md) · [Proof](proof.md)

## From one agent to the next

Decapod keeps the governing record outside the transient model context. An interrupted or replaced agent can inspect the recorded intent, task and workspace custody, prior checks, failed attempts, and remaining obligations. The agent must re-evaluate freshness and authority rather than blindly replaying old operations.

**“Continue PR #1234”** names the [cold-context continuation experiment](convergence.md#cold-context-continuation): a new agent reconstructs the work from recorded state, corrects a genuine failure, obtains fresh exact-candidate proof, and updates the same PR without a transcript handoff. The underlying custody and recovery primitives exist; independent end-to-end demonstration is still being established.

## The Agentic Lifecycle

Decapod structures agent work into an explicit, resumable decision-time lifecycle:

1. **Prompt Gate & Ingestion:** The agent checks untrusted input (`decapod eval --stdin --format json`), reads embedded command contracts (`decapod docs ingest`), and acquires a local or cloud-backed session (`decapod session acquire`).
2. **Task Claiming & Isolation:** The agent claims a `todo` with an explicit lease (`decapod todo claim --id <id> --lease-seconds 3600`) and creates an isolated worktree (`decapod workspace ensure --branch ...`) so overlapping work stays visible and isolated (see [Single-Agent Workflow](../workflows/single-agent.md) and [Multi-Agent Workflow](../workflows/multi-agent.md)).
3. **Decision-Time Orientation & Reflection:** Inside the worktree, the agent calls `decapod infer orientation --task-id <id>` and `decapod rpc --op context.resolve` to load plan constraints, living specs, and task scope. At consequential boundaries, it may pass `--reflection '<json>'` or invoke `decapod rpc --op mentor.obligations` for bounded three-round challenge checks, and query the embedded [Constitution](constitution.md) for engineering reference context.
4. **Implementation & Trajectory Custody:** The agent edits code and living specifications (`.decapod/managed/specs/*`) inside its isolated workspace, records trajectory observations (`decapod govern trajectory record`), reviews changed contracts (`decapod govern plan review-spec`), and checkpoints staged material (`decapod govern artifacts checkpoint`) before committing.
5. **Validation & Exact-Commit Recovery:** The agent runs `decapod validate` on the committed candidate. Failures return typed blockers and recovery guidance rather than passing silently; the agent repairs the branch, commits a new checkpoint, and re-runs `decapod validate` on the exact revised commit (see [Proof](proof.md)).
6. **Publication & Completion:** Passing gates permit `decapod workspace publish` and `decapod todo done --id <id> --validated` (see [Artifacts Reference](../reference/artifacts.md)).

## Key Agent-First Concepts

### 1. Deterministic Context Capsules
Models degrade when flooded with stale or irrelevant prose. Decapod's **Context Capsules** (`decapod govern capsule query`, `decapod rpc --op context.resolve`) select bounded, provenance-tagged slices of doctrine and project state so different agent tools start from the same constraints.

### 2. Living Specifications
Living specifications (`.decapod/managed/specs/*`) are the acting agent's explicit interpretation of the repository. The agent authors and maintains their semantic prose; Decapod requires and validates them (`decapod rpc --op specs.refresh` or `decapod validate --refresh-specs` refreshes supported fingerprints and manifests without inventing authored claims; see [Intent](intent.md)).

An incorrect specification surfaces a misunderstanding before publication. A stale specification means governed work remains incomplete.

### 3. Aptitude & Federated Knowledge
Agents can preserve learned repository conventions and procedural observations across sessions using `decapod data aptitude` and `decapod data federation`, while task custody and unresolved obligations persist in `todo` and `.decapod/governance.json`.

### 4. Structured RPC and Bounded Protocol Adapters (MCP & A2A)
Decapod exposes a CLI, a Decapod-specific structured RPC interface (`decapod rpc --op <op>`), a bounded daemonless stdio **Model Context Protocol (MCP)** adapter (`decapod mcp serve|schema|config`, read-only by default with separately guarded `--allow-mutations`), and a bounded **A2A** Agent Card, handoff validator, and opt-in loopback HTTP adapter (`decapod a2a card|handoff|serve|send`). These remain narrow transport adapter boundaries over the local governance kernel: adapter discovery never proves code delivery, never imports remote authority, and never replaces `decapod validate` (see [Model Context Protocol (MCP)](mcp.md) and [BYOA & Interoperability](interoperability.md)).

## Decision-Time Negative Cases

Agent-first governance fails closed rather than smoothing over broken preconditions:

- **Unregistered or malformed RPC:** Unknown ops return `unknown_op` without initializing project state; malformed or duplicate-key JSON parameters are rejected before dispatch (`tests/interop_conformance.rs`).
- **Missing session or expired claim:** Mutating commands refuse unauthenticated or expired custody rather than silently reassigning ownership (`decapod todo renew` or `decapod todo handoff` is required).
- **Reflection stagnation or blocked escalation:** Repeating an unchanged forbidden-path proposal or asking a routine discoverable question returns `reflect` / `blocked` rather than manufacturing human approval (`tests/infer_precision.rs`).
- **Stale proof or Cloud denial:** Editing files invalidates prior validation; in `backend = "darkmatter"` mode, `repository_denied` or `action_required` halts without falling back to local SQLite (`tests/cloud_managed_session.rs`).
