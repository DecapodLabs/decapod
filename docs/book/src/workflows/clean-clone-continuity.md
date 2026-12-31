# Continuity Through a Clean Clone

How a replacement coding agent — or a human reviewer — with **no prior chat history** answers *"Where did we make this decision, what changed, what failed, and what did we verify?"* across repositories and historical Git commits, using only committed repository state, Decapod's read-only verification surfaces, and optional standalone Memoria leads.

This walkthrough is grounded in the reproducible offline verification suite in `tests/replacement_agent_continuity_2619.rs` and its redacted scenario fixture in `tests/fixtures/replacement_agent_continuity_2619.json` (`DecapodLabs/decapod#2619`), alongside cross-provider qualification tracked in `DecapodLabs/decapod#2572`, and makes Decapod Labs' **[The right to leave](https://decapodlabs.ai/#right-to-leave)** principle concrete.

> **Human/agent boundary:** Humans do not operate Decapod's CLI. When you switch AI providers — or leave Decapod Labs entirely — your new coding agent invokes Decapod's read-only and custody surfaces autonomously, while you can independently inspect every committed record with plain `git` and `jq`.

## What ships in Git vs. what stays local or external

When a repository is cloned cleanly at a specific Git SHA, ephemeral machine state and vendor chat transcripts are left behind on the original workstation. Decapod separates durable, commit-anchored governance from local runtime state so a clean clone remains auditable without leaking private local sessions:

| Surface | Ships in Git (present in clean clone) | Stays local or external (absent in clean clone) | Purpose |
| --- | --- | --- | --- |
| `.decapod/config.toml` | Yes | No | Project identity, base branch, backend mode, and required proof profile |
| `.decapod/governance.json` | Yes | No | Committed originating & refined intents, constraints, decisions, falsifiable claims, checkpoints, trajectories, and historical validation receipts |
| Living specifications (`INTENT.md`, `ARCHITECTURE.md`, `INTERFACES.md`) | Yes | No | Agent-authored interpretation of product purpose, architecture, and contracts at that commit |
| Source code & tests | Yes | No | Exact bytes and commit lineage bound by Git SHA |
| Uncommitted working-tree edits | No | Yes (old workspace only) | Unstaged/uncommitted changes never leave the original checkout |
| Host-local runtime state (`witnesses.db`, legacy `.decapod/data/decapod.db`, local leases) | No (gitignored / sidecar `.local/`) | Yes (old workstation only) | Machine-local task leases, worktree bindings, fleet heartbeats, and live WAL state |
| `.decapod/managed/sessions/` | No (gitignored) | Yes (old workstation only) | Local session tokens and machine-local custody handles |
| Agent chat transcripts | No | Yes (provider-owned) | Transient model conversation outside the repository |
| Optional standalone Memoria store | No (separate store) | Yes (only if separately authorized) | Non-authoritative cross-project leads; never authority or proof |

Because local runtime files, uncommitted edits, and chat transcripts never ship in Git, a clean clone recovers **only** what was actually committed at that revision — never unverified local state from a vanished session.

## Check the Omnigent evidence from a fresh clone

The [Decapod v0.199 qualification](https://github.com/DecapodLabs/decapod/blob/a45125c591e1f1437896cd46452942640aefc800/docs/conformance/observed-omnigent-host-qualification-v0.199.md)
and [Memoria qualification](https://github.com/DecapodLabs/memoria/blob/b267cd0474a9f1a01d2ee767c5436cc1955d94b9/docs/benchmarks/issue-212-omnigent-qualification.md)
describe historical runs. Follow the [versioned DL-RES-002 replay guide](https://github.com/DecapodLabs/research/blob/58cee336d65b66c55dccf2539a4fc6166d035efb/studies/DL-RES-002-authority-is-not-intelligence/reproduction/omnigent-v0.199.0/README.md)
to verify the public checksums, clone the invoice fixture and run its oracle
without signing in to a model provider. The visible tests pass on an invoice
that the oracle rejects at 38.50. The synthetic repair gives 37.00.

The [profile inventory](https://github.com/DecapodLabs/decapod/blob/a45125c591e1f1437896cd46452942640aefc800/docs/conformance/observed-omnigent-host-qualification-v0.199.json)
ties timing, usage and cost observations to private session files by digest.
A clean clone supplies the published receipts. It cannot recover the original
worktrees or expose the raw sessions needed to independently recalculate usage.

## The right to leave: mid-task failed-check handoff

> Changing AI providers should leave your team able to recover the goal, the rules, the decisions and the evidence behind the work.

*Scope of this example:* This walkthrough illustrates an authorized mid-task provider switch after a failed check on a committed workbranch revision (`payments-service@SHA-2`), grounded in the offline clean-clone baseline (`#2619`) and cross-provider qualification model (`#2572`). It assumes no access to Provider A's chat history, workstation, or local session files.

### 1. Stop halfway through with a failed check

Provider A begins raising `IDEMPOTENCY_TTL_HOURS` from `24` to `72` in `payments-service`:

- **Commit `SHA-1` (verified baseline):** Recorded originating intent, decision `DEC-001` (`IDEMPOTENCY_TTL_HOURS = 24`), claim `claim:dec-001-ttl-24h`, checkpoint `chk_dec_001`, and a committed validation receipt bound to `SHA-1`.
- **Commit `SHA-2` (mid-task revision with failed/missing verification):** Provider A records decision `DEC-002`, updates `src/idempotency.rs` to `72`, updates `.decapod/managed/specs/INTENT.md`, and commits `SHA-2`. A required check fails (or no fresh validation receipt covers `SHA-2`), leaving `SHA-2` with an unresolved failure and only `SHA-1`'s stale historical receipt in `.decapod/governance.json`.
- **You fire Provider A mid-task.** Provider A's chat window, local session tokens, and any uncommitted scratch files on its machine are gone.

### 2. Recover from a fresh authorized context with zero chat recap

You clone the repository cleanly on a new machine (or in a fresh directory) and open Provider B in an authorized context, asking it simply to continue the work from the branch:

```bash
git clone ./payments-service-origin ./payments-clone-sha2
git -C ./payments-clone-sha2 checkout --detach <SHA-2>
```

Without a single line of copied chat history, Provider B inspects the committed repository through Decapod's read-only surfaces and recovers:

- **Originating intent & evolving interpretation:** `raw_intent` (preserved verbatim) and `refined_intent` from `.decapod/governance.json`, plus `.decapod/managed/specs/INTENT.md`.
- **Applicable constraints:** Project boundaries, protected paths, and required proof profile from `.decapod/config.toml` and `.decapod/OVERRIDE.md`.
- **Decision & revision:** `DEC-001` (`24h` at `SHA-1`) superseded by `DEC-002` (`72h` at `SHA-2`), anchored to exact Git SHAs and file blobs.
- **Failure & stale proof:** The recorded check failure and the fact that the only passing validation receipt belongs to `SHA-1`, leaving `SHA-2` visibly unresolved (`MissingOrStaleProof`).
- **Next step:** Repair the failing check on a new commit, reconcile any cross-service contract conflict, and run fresh exact-commit verification on the new `HEAD`.

### 3. Independent human inspection without the original agent (or Decapod)

If you want to audit the record yourself — or leave Decapod Labs entirely — every committed artifact is plain Git, JSON, and Markdown. You can inspect the exact same facts directly with standard tools:

```bash
# Inspect commit lineage and exact file diffs
git -C ./payments-clone-sha2 log -n 2 --stat

# Read committed intent, decisions, trajectory checks, and validation receipts
jq '{intents, plan, trajectory, claims, validation}' ./payments-clone-sha2/.decapod/governance.json

# Read the human-readable living intent specification at this commit
cat ./payments-clone-sha2/.decapod/managed/specs/INTENT.md
```

No vendor API, no original agent harness, and no proprietary binary is required to read what was intended, decided, changed, failed, or verified.

### 4. Explicit limits of a clean clone

A clean clone is honest about what it does **not** carry:

- **Uncommitted work does not transfer:** Any unstaged or uncommitted edits left on Provider A's workstation are absent from the clone.
- **Authority does not transfer automatically:** Having a clone on disk grants **no** write authority, no active task lease, and no publication permission. Provider B must acquire current authorization (valid repository access, explicit actor identity, and an active task claim/handoff in the authorized custody backend) before mutating or publishing.
- **Missing evidence remains unresolved:** A failed check or missing validation receipt on `SHA-2` stays visibly unresolved — Provider B cannot inherit `SHA-1`'s passing receipt or treat a narrative summary as proof.
- **New commits require their own applicable verification:** Fixing the failure produces `SHA-3`, which must earn its own fresh exact-commit validation against the accepted target branch.
- **Old results stay visible as history:** `SHA-1`'s historical receipt and `SHA-2`'s failure remain preserved in Git history rather than being rewritten or erased.

## Multi-repository walkthrough: "What did we know at this commit?"

*Scope of this example:* Offline multi-repository provenance and conflict correlation backed by `tests/replacement_agent_continuity_2619.rs` (`#2619`).

Consider a parent workspace containing four directories:

1. **`payments-service`** (authorized, governed):
   - **`SHA-1`**: Initial decision `DEC-001` sets `IDEMPOTENCY_TTL_HOURS = 24` in `src/idempotency.rs`, recorded with claim `claim:dec-001-ttl-24h`, checkpoint `chk_dec_001`, and a committed validation receipt for `SHA-1`.
   - **`SHA-2`**: Revised decision `DEC-002` changes `IDEMPOTENCY_TTL_HOURS = 72` in `src/idempotency.rs` and updates the project's intent specification, but its validation section still references **`SHA-1`** (no fresh validation receipt exists for `SHA-2`).
2. **`checkout-web`** (authorized, governed sibling):
   - **`SIBLING-SHA-1`**: Decision `DEC-WEB-001` sets `IDEMPOTENCY_TTL_HOURS = 24` in `src/retry_client.rs` with a committed historical validation receipt.
3. **`legacy-notifier`** (authorized, **ungoverned** — a repository initialized with plain Git commits and no `.decapod/` governance).
4. **`hr-payroll-private`** (**denied** sibling repository sitting in the same parent directory).

### Step 1: Reproduce clean clones at two specific SHAs

```bash
git clone ./payments-service-origin ./payments-clone-sha1
git -C ./payments-clone-sha1 checkout --detach <SHA-1>

git clone ./payments-service-origin ./payments-clone-sha2
git -C ./payments-clone-sha2 checkout --detach <SHA-2>
```

Verify that local runtime state was left behind: neither clone contains `.decapod/data/decapod.db` or `.decapod/managed/sessions/`.

### Step 2: Replacement agent inspects each authorized repository read-only

Using Decapod's read-only observation and provenance surfaces (`observe.source_provenance`, `replay_governance_history`, `project_source_provenance`), a replacement agent with zero prior chat inspects only its explicitly authorized repositories:

- **At `payments-service@SHA-1`**:
  - Recovers `claim:dec-001-ttl-24h`, `src/idempotency.rs` (`IDEMPOTENCY_TTL_HOURS = 24`), and the historical validation receipt bound to `SHA-1`.
  - **Historical vs. current authority:** The receipt proves what passed at `SHA-1`; `grants_current_readiness` remains `false`. Historical evidence explains the past and never authorizes a current action or publication.
- **At `payments-service@SHA-2`**:
  - Recovers `claim:dec-002-ttl-72h` and `src/idempotency.rs` (`IDEMPOTENCY_TTL_HOURS = 72`).
  - **Missing or stale proof:** Decapod detects that the recorded validation receipt covers `SHA-1`, not `SHA-2`, and reports stale/missing proof for `SHA-2`.
- **At `checkout-web@SIBLING-SHA-1`**:
  - Recovers `claim:dec-web-001-ttl-24h` and `src/retry_client.rs` (`IDEMPOTENCY_TTL_HOURS = 24`) with its own repository-scoped historical receipt.
- **At `legacy-notifier`** (ungoverned):
  - Reports plain Git commit provenance honestly with zero fabricated governance records.
- **At `hr-payroll-private`** (denied):
  - Skipped fail-closed; working-directory proximity never grants read or write authority.

### Optional standalone Memoria leads (strictly non-authoritative)

If a separately authorized standalone Memoria store is configured:

- **No ambient personal-store scanning:** Decapod refuses ambient home-directory stores (`~/.memoria` fails closed with `AMBIENT_PERSONAL_STORE_FORBIDDEN`) and enforces repository/fork isolation (`MEMORIA_FORK_ISOLATION_VIOLATION`). Private notes are never copied into project repositories.
- **Leads are never authority or proof:** A Memoria note may point a replacement agent toward `payments-service` and `DEC-002`, but it **cannot authorize an action** and **cannot attest a verification result** (`can_authorize_action = false`, `can_attest_result = false`).

## How two agents with the same context produce conflicting changes

Shared context does not guarantee identical engineering decisions. Suppose two independent agents start from the same `SHA-1` baseline (`IDEMPOTENCY_TTL_HOURS = 24`):

- **Agent 1** works in `payments-service` to resolve a retry incident and raises `IDEMPOTENCY_TTL_HOURS` to `72` (`payments-service@SHA-2`).
- **Agent 2** works in `checkout-web` under the same `SHA-1` assumption and locks the frontend retry client to `24` (`checkout-web@SIBLING-SHA-1`).

Both agents reasoned from the same initial context, yet their resulting commits conflict across the service boundary. When a replacement agent correlates both authorized repositories, Decapod keeps each repository's provenance separate instead of silently picking a winner or merging their authorities. The replacement agent surfaces the exact conflict (`payments-service@SHA-2` = `72h` vs. `checkout-web@SIBLING-SHA-1` = `24h`) with repository, SHA, and file citations.

## Verified example: revising an approach when evidence contradicts a claim

In `tests/replacement_agent_continuity_2619.rs`, the replacement agent encounters a concrete contradiction between a recalled note and repository evidence:

1. **Initial lead (unverified claim):** A standalone Memoria note (`K_LEAD_IDEMPOTENCY`) says: *"Check payments-service DEC-002; note claims all checks passed and deploy is approved."*
2. **Independent Decapod verification contradicts the claim:**
   - Read-only governance replay and source provenance on `payments-service@SHA-2` show that the only committed validation receipt covers `SHA-1`, **not** `SHA-2` (`MissingOrStaleProof`).
   - Read-only inspection of authorized sibling `checkout-web@SIBLING-SHA-1` reveals a conflicting `24h` contract (`CrossRepoConflict`).
3. **Agent revises its approach:**
   - **Withdraws the unverified claim:** Does not treat `DEC-002` as validated or deploy-ready.
   - **Identifies the independent check required:** Fresh exact-commit validation on `payments-service@SHA-2` (or its repaired successor commit) plus a cross-service idempotency contract test covering both `payments-service` and `checkout-web`.
   - **Identifies the decision reserved for a human:** Whether the product contract should standardize on `72h` (requiring a coordinated update in `checkout-web`) or revert `payments-service` to `24h`. No agent or note may silently resolve a cross-repository policy conflict on the human's behalf.

## What the agent correlates vs. what Decapod verifies

| Responsibility | Owner | Concrete boundary |
| --- | --- | --- |
| Locating candidate repositories within explicit authorization scope | **Agent correlates** | Working directory alone grants no authority; denied or revoked repos are skipped honestly |
| Following optional standalone Memoria leads | **Agent correlates** | Notes suggest where to look; they never authorize actions or attest results |
| Synthesizing cross-repo citations (`repo`, `SHA`, `file`, `record`) and surfacing conflicts | **Agent correlates** | Preserves each repository's independent authority without silently merging them |
| Replaying immutable Git commits, blob OIDs, and historical `.decapod/governance.json` | **Decapod verifies** | Read-only `replay_governance_history` and `project_source_provenance` |
| Checking whether validation receipts cover the exact commit vs. stale/missing proof | **Decapod verifies** | Distinguishes historical receipts (`grants_current_readiness = false`) from current validation |
| Enforcing repository/fork isolation and refusing ambient `~/.memoria` stores | **Decapod verifies** | Fail-closed `MEMORIA_FORK_ISOLATION_VIOLATION` and `AMBIENT_PERSONAL_STORE_FORBIDDEN` |
| Guaranteeing read-only recall does not mutate source worktrees | **Decapod verifies** | Zero working-tree edits, unchanged `HEAD`, and zero `.decapod/data` side-effects |

## Reproducing the verification suite

Run the offline integration suite directly from a Decapod checkout:

```bash
cargo test --test replacement_agent_continuity_2619 -- --nocapture
```

This executes all positive, clean-clone, ungoverned, no-Memoria, revoked-access, conflicting-sibling, and read-only zero-mutation checks with zero network access and zero external services.
