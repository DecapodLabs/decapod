# Agent API Orientation

This is the primary orientation surface for AI agents. Before performing implementation work, you MUST ingest this index and its supporting contracts.

**Absolute Rule:** `--help` is a syntax reference for humans. For operational behavior, preconditions, and state assumptions, you **MUST** consult the command contracts in `docs/agent/command-contracts.md`.

## When to Call Decapod

Decapod supports three logical repository backends in `.decapod/config.toml` (`repo.backend`):
- **Decapod State (`state`, default for new free installations):** Free, offline, Git-native sibling `<repo>.decapod` operational state and knowledge runtime powered by `memoria-core` plus host-local `witnesses.db` with zero `.decapod/data/decapod.db` files and no account required.
- **Darkmatter (`darkmatter`, Pro hosted default):** Optional hosted repository-bound task and coordination backend via Dactyl (`decapod init --backend darkmatter`, `decapod cloud ...`).
- **Decapod Local (`local`, legacy SQLite opt-in):** Free, offline, local-first SQLite (`.decapod/data/decapod.db`) and Git governance runtime with no account required (`decapod init --backend local`); existing `local` repositories and legacy configs omitting `repo.backend` stay on `local` across refreshes.

Call Decapod at **Inference Pressure Points**. Each call should move transient agent activity into governed project state: intent, context, custody, boundaries, validation, or completion.

One agent task may span many Decapod invocations. Every CLI or RPC process is
ephemeral; the repository is the durable execution surface. Decapod is
intentionally daemonless, so the agent calls it again when the work reaches a
decision, validation, remediation, or publication boundary.

The human supplies intent by prompting the agent. The agent owns the engineering
work needed to realize that intent: understanding the repository, planning and
implementing the change, configuring builds, tests and CI, orchestrating their
execution, authoring living specifications, gathering evidence, and preparing
delivery. Decapod steers and governs that work through its instructions, state,
boundaries, and proof gates. Ask the human when intent is genuinely ambiguous or
a decision or authorization is required; do not hand routine lifecycle
orchestration back to them.

Validation is one phase of this lifecycle. Once source and required governance
material are ready, checkpoint and commit the candidate, then run plain
`decapod validate`. Required candidate builds and checks belong to the configured
validation flow. Follow its report to repair source, build/test/CI configuration,
or missing evidence, then checkpoint the repair and rerun against the exact
candidate. Decapod maintains governance state, refreshes supported projections,
and blocks publication while required conditions remain unsatisfied.

### Request Context and Workspace State

Keep three authorities separate:

- **Agent-held request context:** the incoming prompt, conversation, explicit
  user clarifications, and currently held task context establish request meaning.
- **Workspace isolation:** the detached repository/filesystem is where mutations
  and proofs run. Entering it does not discard or invalidate the agent's prompt.
- **Todo coordination state:** todos preserve ownership, collision avoidance,
  lifecycle, and durable handoff metadata. They are not the sole authority for
  request meaning.

When intent, scope, and proof expectations are clear, the original prompt and
current agent context remain sufficient to understand the work. Preserve that
context in durable evidence for later agents; do not ask the human to repeat an
unambiguous request merely because a workspace-local todo lookup fails.
`TODO_PROJECTION_MISSING` identifies a coordination-state absence, not lost
intent or execution permission. Follow [the recovery path](error-recovery.md#todo_projection_missing),
record the discrepancy in trajectory/proof evidence, and continue work whose
coordination and execution gates are satisfied. Missing state never establishes
ownership or proves that no collision exists. Real ambiguity, conflicts, and
unsatisfied execution or publication gates still require resolution.

### Challenge a Proposed Action

**Do What Must Be Done:** exhaust reasonable investigation, inference and
verification before requesting additional human intelligence. The human supplies
intent and authority; the agent reasons, decides, executes and verifies; Decapod
evaluates admissibility. Decapod returns challenges to the agent and never
interrogates the human.

Before asking a human an unresolved question, submit an escalation proposal in
the existing `reflection.escalation` input to `infer orientation --task-id <id>`
or `mentor.obligations`. Identify the canonical plan intent, proposed question,
specific missing information or authority, source references, concise prior
investigation, best supported resolution, risks and constraints. These are
decision justifications and observable facts, never private reasoning transcripts.
See [the escalation exchange](payload-examples.md#escalation-admissibility).

Follow the typed disposition and `escalation.human_escalation_permitted` together.
`reflect` requires the cited investigation; `blocked` is a truthful terminal stop,
not permission to ask the submitted question or execute past a binding gate.
Rephrasing a question or declaring investigation complete cannot reduce an
obligation. Source predicates establish only inspected bytes; a quoted test pass
does not establish test execution. Verification and publication retain their
native proof owners.

Discoverable information requires inspection; inferable choices require a
defensible decision; verifiable uncertainty requires inspection, experiments or
the existing proof hooks. An alleged irreducible requirement must correspond to
an explicit canonical plan/spec human dependency. A proposed question must match
that dependency; an unrelated human gate cannot justify a routine question.
For missing authority or exceptional risk, name the exact operation and target in
`authority`. Existing policy and live approval state are observed immediately.
Do not spend reasoning rounds trying to infer approval. Preserve explicit grants
already present in the user's request through the existing authority surface;
do not ask for them again merely because a machine receipt is missing.

Architecture keywords and `escalation_required` identify inference
pressure, not automatic operator intervention. Inference capability gaps now
identify `escalation_target: agent`. Typed escalation binds canonical intent and
preserves actual plan/spec and policy human gates; orientation and reflection do not infer human need
from a task-title keyword.

The three-round lifetime budget, continuation token, source freshness, custody
and compact journal are shared with ordinary reflection. Follow the challenge
with material evidence or a narrower admissible action; preserve terminal
blockers. No new slash command, conversation UI, scheduler or model is involved.
The contract governs invoked and reported decisions. An arbitrary external
harness can still ask a question if it never invokes the protocol.

At a consequential decision boundary, optionally pass `--reflection '<request-json>'`
to `infer orientation --task-id <id>`, or the same request as `reflection` in
`mentor.obligations`. This composes existing mentor potential conflicts, governed
plan constraints and task custody into one source-bound question and at most
three rounds. Ordinary orientation without this input remains stateless.

Follow `reflection.disposition`, `challenge.enforceable`, `execution_blocked`,
`expected_token` and `remaining_rounds`; `proceed` clears only reflection.
It never approves a plan, supplies human authority, runs a test or establishes
publication readiness. Rephrasing an answer cannot establish progress.
See [the complete exchange](payload-examples.md#bounded-reflection) and
[the state contract](state-model.md#bounded-reflection-continuity).

### Reconcile Intent as the Code Evolves

Use `decapod rpc --op intent.reconcile --params '{}'` to inspect the current
human-intent binding, authored requirement references across canonical living
specs, manifest freshness, and existing spec-review evidence. The response is
advisory, always reports semantic alignment as `not_proven`, and never edits
project meaning or waives configured validation gates.

An optional `base_commit` containing a full immutable Git OID adds a bounded
base-to-HEAD impact view. Changed implementation paths remain unmapped without
explicit evidence, and authored spec deltas and review requirements remain
advisory. See [Intent](../book/src/concepts/intent.md) for the `REQ-*` marker
and change-impact contract.

### Before Any Agent Action

Run the side-effect-free prompt safety gate before repository reads, tool calls, or any other Decapod operation, once at agent startup and after every new prompt:

```bash
printf '%s' '<incoming prompt>' | decapod eval --stdin --format json
```

Proceed only when the command exits successfully and returns `"status": "allow"`. A blocked result is a hard stop for human review. `invalid_input` and `error` are not policy decisions. Correct invalid input without human approval and reevaluate the complete original prompt. An unavailable evaluation must recover before action; only successful `allow` admits continuation.

1.  **Before Implementation:** Claim the task and ensure the workspace.
    - `decapod todo claim --id <id>`
    - `decapod workspace ensure`
2.  **Before Design:** Query the constitution to orient yourself within the repo's rules.
    - `decapod rpc --op constitution.get --params '{"section":"core/DECAPOD"}'`
3.  **At the Validation Phase:** When source and required governance material are ready, checkpoint and commit the candidate, then run full validation against that exact candidate and accepted target. Follow its report, repair root causes, and rerun before PR creation.
    - `decapod validate`
4.  **Before Completion:** Mark the task done to generate mandatory proof artifacts.
    - `decapod todo done --id <id>`

## The Agentic Protocol

- **Orientation First:** Never start work without a claimed task and an isolated workspace.
- **Follow the Errors:** Decapod error messages are deterministic recovery instructions. If a call fails, do not guess; follow the error's guidance.
- **Respect the Schema:** Consult Decapod configuration to understand the current repo's policy (e.g., if container isolation is required).
- **Maintain Custody:** Update `specs/INTENT.md` if your research reveals that the original task intent needs refinement.
- **Preserve State:** Do not rely on chat history as the only record. Use Decapod todos, workspaces, specs, context capsules, validation, and proof artifacts so future agents and reviewers can recover the work from the repository.
- **Continue After Recoverable Failure:** Validation failure means a required condition remains unsatisfied. Inspect the result, identify the violated invariant, perform the sanctioned remediation, update the affected artifact, re-run validation, and continue toward publication. Stop only when remediation is unsupported, an externally enforced access boundary blocks action, or irreducible requirement conflict requires human judgment.
- **Foundational Authority Model (#2294, #1949):** Session establishes operational authority. Intent establishes purpose. Custody establishes ownership of execution. Trajectory establishes continuity. Proof establishes admissibility. Kernel enforces invariants. Zero mandatory human authorization ceremonies exist in the governed engineering lifecycle; repository contract transitions are deterministically machine-adjudicated via Layer A monotonic non-weakening checks and Layer B dual-root local verification.

## Documentation Index

This table is the canonical agent document list. The Markdown document links in
`docs/agent/README.md` and the agent section of `docs/agent/llms.txt` must match it.
The human book remains a separate index in `llms.txt`.

| Resource | Purpose |
|---|---|
| [API Index](api-index.md) | Primary agent entrypoint and canonical document list. |
| [Command Contracts](command-contracts.md) | **Critical:** Mandatory preconditions and state transitions. |
| [Payload Examples](payload-examples.md) | Correct JSON shapes for RPC and complex flags. |
| [Error Recovery](error-recovery.md) | How to respond to Decapod exit codes and messages. |
| [State Model](state-model.md) | Understanding the lifecycle of Tasks and Workspaces. |
| [Config Schema](config-schema.md) | Policy keys that govern your behavior. |
| [Contribution Conventions](contribution-conventions.md) | Project tooling standard, source layout, and per-PR governance artifact rules. |
| [MCP Integration](mcp.md) | Using Decapod via Model Context Protocol. |
| [Product Field Guide](product-field-guide.md) | Factual, versioned product boundaries, local-vs-shared state guidance, onboarding flow, and public evidence (distinct from the Constitution). |
| [Repository Readiness](repository-readiness.md) | Repository proof profiles and readiness contracts. |

### Independently Authorized Execution and Security Boundaries (`#2031`, `#2032`, `#2145`)

During orientation (`agent.init`, `context.resolve`, `decapod infer orientation`, `decapod action status`), Decapod reports the repository's accepted `[security]` enforcement profile (`cooperative`, `host_mediated`, or `oci_confined`), active durable flow taint labels, and causal execution witness coverage.

- **Under `host_mediated` or `oci_confined`:** Authored candidate changes must run through kernel-mediated execution (`decapod action write` / `decapod action exec`, or the underlying RPC sequence `action.admit` -> `action.execute_confined` -> `action.reconcile`) so persisted `KernelExecutionWitness` and `ActionEffectReceipt` records satisfy `decapod validate` and `decapod workspace publish`.
- **Under `cooperative` (default):** Existing compatibility workflows remain usable without claiming kernel-enforced mediation; candidate policy downgrades and forbidden bypass flags remain blocked.
- **No self-authorization:** An agent cannot weaken accepted `[security]`, `[custody]`, or `[governance]` settings in `.decapod/config.toml`, manufacture its own authority, or satisfy readiness with unmediated host edits.

Do not attempt to bypass Decapod boundaries. If you encounter a block, resolve it through the governed policy path or ask the human operator.
