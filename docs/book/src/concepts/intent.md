# Intent

Intent is the desired outcome of the work.

We distinguish originating intent from its evolving interpretation. As knowledge accumulates, agents refine their understanding, reconcile specifications, and adapt their approach toward fulfillment.

In Decapod, intent is preserved per commit, together with the constraints governing its pursuit, the decisions shaping its trajectory, and the falsifiable claims and evidence by which fulfillment is evaluated.

This makes convergence toward intent observable and auditable, independent of any particular agent, model, or session.

> **Human/agent boundary:** Humans state desired outcomes, supply constraints, and exercise judgment on what ships. Humans do not operate Decapod's CLI; coding agents invoke the kernel autonomously to record intent, reconcile specifications, and collect commit-bound evidence.

## Convergence is the objective

**Governance is the mechanism. Convergence is the objective.**

Recognizing the importance of intent and making intent a first-class engineering primitive are two different accomplishments. Decapod treats intent as durable, repository-owned engineering state, not merely a transient property of an individual prompt, chat session, specification document, or application workflow.

- **Intent** establishes the desired outcome.
- **Knowledge** informs the approach.
- **Specifications** evolve through reconciliation.
- **Constraints** bound admissible action.
- **Decisions** shape the trajectory.
- **Falsifiable claims and applicable verification evidence** establish which obligations have actually been satisfied.

Intent must govern the work itself rather than appearing only in an after-the-fact log. Consider a failure mode where an agent tasked with discovering product or documentation friction instead silently works around every defect and ships a polished application: implementation succeeded, yet the originating intent failed. Keeping originating intent distinct from implementation progress makes that divergence observable.

**Architectural objective vs. empirical claim:** Decapod is designed to improve convergence toward intent across concurrent agents, models, harnesses, and sessions. That design objective is **not** a claim that governance guarantees convergence or that passing tests prove complete semantic alignment. Whether governed agents converge more reliably than comparable ungoverned agents — with less rework, context loss, and avoidable human intervention while preserving authority, boundaries, and independently verifiable outcomes — is a **falsifiable research question**. Any comparative claim of improvement requires controlled, comparable evidence and must report failures and unresolved or unproven outcomes rather than treating a shipped artifact as proof of fulfillment.

## Continuity without human context reconstruction

Without durable, recoverable engineering state, the person directing the work becomes the continuity mechanism. Switching models, harnesses, providers, or sessions forces that person to reconstruct from memory what was intended, what was decided, which constraints apply, what was already attempted, and what remains unproven.

The objective is not to remove human direction. It is to remove dependence on human memory as the mechanism of engineering continuity by making continuity a property of repository-owned state, independent of any individual's memory or AI provider.

In founder firsthand usage across multiple providers, repository-owned continuity reduces the need to repeatedly reconstruct project history from memory. That firsthand experience is distinct from a generalized, empirically qualified performance claim. Reducing avoidable context reconstruction must **never** suppress legitimate requests for new direction, resolution of genuinely unresolved ambiguity, required approvals, or escalation — and must never incentivize guessing, concealing uncertainty, or bypassing authority.

## Toward judgment and cumulative engineering

When engineering continuity lives in the repository rather than in human recall or vendor chat transcripts, the person directing the work spends less attention maintaining continuity across providers and more attention exercising judgment over outcomes, tradeoffs, and evidence. Engineering becomes cumulative not merely because code accumulates, but because the knowledge, reasoning, constraints, and verification evidence underlying that code persist alongside it.

Experiential effects such as continuity across sessions and providers, reduced repeated recall, revisable autonomous approaches, accumulated reasoning, multi-contributor coherence, and evidence-based evaluation are potential research dimensions rather than guaranteed outcomes.

**Long-horizon governance thesis (thesis, not product guarantee):** As intelligence becomes capable of constructing its own abstractions, choosing tools, evaluating alternatives, and revising implementations as it encounters reality, the limiting factor shifts from prescribing *how* work is performed to preserving *what* the work is meant to accomplish. The proposition that enduring engineering infrastructure governs intelligence toward an outcome without prescribing the solution — while much contemporary tooling becomes incidental — is a **long-horizon research thesis**, not a literal prediction or product guarantee. Agent capability never makes explicit boundaries, authorization, necessary human approval, or revision-bound proof optional.

## Intent-first, not specification-free

Being intent-first does **not** mean abandoning design, specifications, or acceptance criteria. Specifications can be derived and reconciled by agents from originating desired outcome, constraints, and accumulating evidence rather than requiring exhaustive upfront human architecture before any code is written.

An evolving specification is **never** permission to erase an accepted obligation, collapse working interpretation into originating intent, or ship unverified experimentation. Specification formalization and reconciliation remain a pre-implementation and pre-publication discipline serving the originating intent, not a competing definition of intent.

### Synthetic progression: from sparse intent to reconciled outcome

The following synthetic example illustrates how originating intent and decision/evidence references stay anchored across commits as understanding improves (illustrating the architectural model; convergence is neither automatic nor zero-cost):

```text
sparse intent -> initial hypothesis -> incremental delivery -> new knowledge -> spec reconciliation -> corrected outcome
```

| Commit | Originating Intent (preserved) | Working Interpretation & Spec State | Decision & Evidence References |
| --- | --- | --- | --- |
| **Commit 1** (`initial hypothesis`) | *"Prevent duplicate charges during webhook retries."* (`raw_intent`) | Initial `specs/INTENT.md` and `specs/ARCHITECTURE.md` hypothesize a 24-hour idempotency window (`refined_intent`). | Decision `DEC-001` recorded; unit test claim bound to Commit 1. |
| **Commit 2** (`incremental delivery`) | Unchanged (`raw_intent` preserved verbatim) | Implementation delivers 24-hour key deduplication under recorded constraints. | Checkpoint + validation receipt bound strictly to Commit 2. |
| **Commit 3** (`new knowledge -> spec reconciliation`) | Unchanged (`raw_intent` preserved verbatim) | Incident evidence shows bank settlement retries arrive up to 72 hours later; agent reconciles `specs/INTENT.md` and `specs/INTERFACES.md` to 72 hours without overwriting Commit 1's originating intent. | Decision `DEC-002` supersedes `DEC-001`; Commit 2 receipt becomes stale; pending verification stays visibly unresolved. |
| **Commit 4** (`corrected outcome`) | Unchanged (`raw_intent` preserved verbatim) | Implementation and contract tests match the reconciled 72-hour specification. | Fresh exact-commit validation receipt bound to Commit 4; full lineage (`DEC-001 -> DEC-002`) remains auditable in Git. |

Explicit iteration differs from the absence of design or acceptance criteria: every commit preserves the originating intent, surfaces unresolved obligations, and requires fresh applicable evidence before acceptance.

## Complementary durable boundaries

Intent-first engineering relies on distinct, complementary boundaries rather than collapsing knowledge, issue trackers, and governance into one undifferentiated store:

- **Knowledge informs intent:** Authorized knowledge stores (such as repository-owned Memoria or other authorized evidence) supply background facts, prior incidents, and domain context that help an agent form and revise its approach. Knowledge leads are never authority and never attest verification results.
- **Issues carry optional intake and context:** An issue tracker (GitHub Issues, Linear, Jira, etc.) can carry desired-but-unfulfilled work and human discussion. Issue trackers are optional intake and context — never a substitute for canonical intent, repository constraints, or execution authority.
- **Decapod owns governance and evidence custody:** Decapod owns admissibility, applicable constraints, recorded decisions, execution trajectory, and commit-bound verification evidence.

The same governance contract can apply to non-code workflows — such as personal-memory data operations (recording, classifying, redacting, or migrating entries under explicit scope and policy rules) — without assuming software-build or unit-test proof requirements. What changes is the applicable verification contract for the domain, not the separation between intent, constraints, decisions, and evidence.

Across every domain, Decapod preserves a strict three-way distinction:

1. **Proof of governed admission:** Evidence that an action was evaluated against applicable constraints, authority, and policy gates before execution.
2. **Proof of substantive outcome:** Independent verification evidence that the resulting artifact or state satisfies the declared falsifiable criteria.
3. **Model self-report:** An agent's own narrative claim that work is complete or correct — never equivalent to either governed admission or substantive proof.

This separation is an architectural explanation of Decapod's assurance boundary, not a universal empirical claim.

## Spec-First Discipline & Intent Pressure

Within the intent-first lifecycle, agents still formalize and reconcile specifications before implementing changes rather than guessing silently:

1. **Capture:** The agent captures scoped work in Decapod's task and governance records before editing source files.
2. **Formalize & Reconcile:** The agent updates or verifies the living specifications under `.decapod/managed/specs/` (`INTENT.md`, `ARCHITECTURE.md`, `INTERFACES.md`, and sibling specs) so its current interpretation is explicit and reviewable alongside code (see [Artifacts Reference](../reference/artifacts.md)).
3. **Validate:** Required checks execute against the exact candidate commit and recorded acceptance criteria. A mismatch the checks detect fails; an unexpressed semantic misunderstanding may remain `not_proven` (see [Proof & Validation](proof.md)).

### Intent Pressure

"Intent Pressure" occurs when an agent encounters ambiguity. Decapod's rule is that **uncertainty must be preserved, not compressed**. If an agent is 70% sure of a requirement, it must not guess the remaining 30%; it records the ambiguity in the governed plan or living specifications and escalates only when irreducible ambiguity or missing human authority remains after local investigation.

## Canonical instruction custody

Decapod stores durable intent custody in `.decapod/governance.json`. Its `intents` map keeps the recorded original request (`raw_intent`) distinct from the agent's working interpretation (`refined_intent`). The same repository-owned document carries the current plan, trajectory, claims, and validation receipts; there is no second human-intent store.

An original request must not be silently rewritten by an updated plan or a new model's interpretation. The same intent identity preserves its original recorded text. Materially new human instructions use separate identity and explicit provenance; existing Git history remains recoverable. The kernel can preserve recorded bytes and enforce stated requirements, but an agent-supplied assertion about who said something is not authenticated human consent.

The governed plan's instruction blockers have one meaning across preparation, implementation, validation, and publication: missing intent, unknowns, unresolved human questions or contradictory instructions, and pending human spec-review decisions are not approval. The agent must correct the plan, explicitly reaccept the revised execution contract, and revalidate affected evidence.

## Continuous Intent Reconciliation

The governed plan records the request **as captured or interpreted by the agent**; agent-authored project specifications express its current understanding. This is not independent proof of the original human words or their meaning. Changes to source code cannot silently authorize a change to recorded intent, and the kernel does not infer a missing human approval from an agent statement. The authoritative request/clarification lineage and contradictory-prompt arbitration are tracked in [#1761](https://github.com/DecapodLabs/decapod/issues/1761), and related intent-custody kernel hardening is tracked in [#2661](https://github.com/DecapodLabs/decapod/issues/2661).

The coding agent generates code and proposed spec updates; Decapod's read-only reconciliation surface (`intent.reconcile`, invoked by the agent) reports observable mismatches — outdated manifest snapshots, missing canonical specs, unresolved human questions, and stale bound spec reviews — while retaining existing governance and proof gates. Hash agreement establishes input freshness, not semantic correctness.

For stable cross-document traceability, an agent may place an exact standalone marker before a requirement in the authored portion of `.decapod/managed/specs/INTENT.md`:

```markdown
<!-- decapod:requirement REQ-OFFLINE-EDIT -->
Offline editing remains available without connectivity.
```

The agent references that same marker in the authored sections of the relevant architecture, interface, semantics, security, operations, or validation document. Only `INTENT.md` defines an ID; other documents merely reference it. IDs must be `REQ-` followed by uppercase letters, digits, hyphens, or underscores, at most 64 bytes total, and never placed in generated blocks or code fences. Missing, duplicate, invalid, orphaned, and unvalidated references remain visible. A reference is an agent-authored traceability assertion — never evidence that code satisfies the requirement or that a test passed.

## Immutable change impact

When an agent requests a bounded Git comparison against a **full immutable base commit ID**, Decapod compares that ancestor commit against `HEAD` (excluding uncommitted working-tree changes and never silently resolving a moving branch name).

The additive `change_impact` report lists changed paths and status (including renames), authored material-spec changes versus generated-only projection updates, and `REQ-` identifiers explicitly present in changed authored specs. It separately exposes changed implementation paths that have **no verified code-to-requirement mapping**. A marker appearing in a spec cannot establish that any changed code implements it.

Unsupported or oversized paths and incomplete observations are reported with `complete: false`, without inferring unaffected files. Invalid or symbolic base identifiers fail explicitly. `review_needed` and `evidence_needed` are advisory; neither field satisfies spec review, validation, or publication proof. A reported `not_proven` is not a test failure and cannot be treated as `proven`.
