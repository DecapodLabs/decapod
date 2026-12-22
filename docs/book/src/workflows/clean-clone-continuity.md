# Continuity Through a Clean Clone

How a replacement coding agent with **no prior chat history** answers *"Where did we make this decision, what changed, and what did we verify?"* across repositories and historical Git commits — using only committed repository state, Decapod's read-only verification surfaces, and optional standalone Memoria leads.

This walkthrough is backed by the reproducible offline verification suite in `tests/replacement_agent_continuity_2619.rs` and its redacted scenario fixture in `tests/fixtures/replacement_agent_continuity_2619.json` (`DecapodLabs/decapod#2619`).

## What ships in Git vs. what stays in local SQLite

When a repository is cloned cleanly at a specific Git SHA, ephemeral machine state is left behind on the original workstation. Decapod separates durable, commit-anchored governance from local runtime state so a clean clone remains auditable without leaking private local sessions:

| Surface | Ships in Git (present in clean clone) | Stays local (absent in clean clone) | Purpose |
| --- | --- | --- | --- |
| `.decapod/config.toml` | Yes | No | Project identity, base branch, backend mode, and required proof profile |
| `.decapod/governance.json` | Yes | No | Committed intents, falsifiable claims, checkpoints, trajectories, and historical validation receipts |
| Living specifications (`INTENT.md`, `ARCHITECTURE.md`, `INTERFACES.md`) | Yes | No | Agent-authored interpretation of product purpose, architecture, and contracts at that commit |
| Source code & tests | Yes | No | Exact bytes and commit lineage bound by Git SHA |
| `.decapod/data/decapod.db` (SQLite) | No (gitignored) | Yes | Local task leases, worktree bindings, fleet heartbeats, and live WAL state |
| `.decapod/managed/sessions/` | No (gitignored) | Yes | Local session tokens and machine-local custody handles |
| Agent chat transcripts | No | Yes | Transient model conversation outside the repository |

Because `.decapod/data/decapod.db` and session files never ship in Git, a replacement agent starting from a clean clone recovers **only** what was actually committed at that revision — never unverified local state from a vanished session.

## Walkthrough: "What did we know at this commit?"

Consider a parent workspace containing four directories:

1. **`payments-service`** (authorized, governed):
   - **`SHA-1`**: Initial decision `DEC-001` sets `IDEMPOTENCY_TTL_HOURS = 24` in `src/idempotency.rs`, recorded with claim `claim:dec-001-ttl-24h`, checkpoint `chk_dec_001`, and a committed validation receipt for `SHA-1`.
   - **`SHA-2`**: Revised decision `DEC-002` changes `IDEMPOTENCY_TTL_HOURS = 72` in `src/idempotency.rs` and updates the project's intent specification, but its validation section still references **`SHA-1`** (no fresh validation receipt exists for `SHA-2`).
2. **`checkout-web`** (authorized, governed sibling):
   - **`SIBLING-SHA-1`**: Decision `DEC-WEB-001` sets `IDEMPOTENCY_TTL_HOURS = 24` in `src/retry_client.rs` with a committed historical validation receipt.
3. **`legacy-notifier`** (authorized, **ungoverned** — e.g., a repository initialized today with plain Git commits and no `.decapod/` governance).
4. **`hr-payroll-private`** (**denied** sibling repository sitting in the same parent directory).

### Step 1: Reproduce clean clones at two specific SHAs

```bash
git clone ./payments-service-origin ./payments-clone-sha1
git -C ./payments-clone-sha1 checkout --detach <SHA-1>

git clone ./payments-service-origin ./payments-clone-sha2
git -C ./payments-clone-sha2 checkout --detach <SHA-2>
```

Verify that local runtime state was left behind: neither clone contains `.decapod/data/decapod.db` or `.decapod/managed/sessions/`.

### Step 2: Inspect each authorized repository read-only

Using Decapod's read-only inspection surfaces (such as `decapod observe timeline`, `decapod rpc --op observe.source_provenance`, and `replay_governance_history` / `project_source_provenance`), a replacement agent with zero prior chat inspects only its explicitly authorized repositories:

- **At `payments-service@SHA-1`**:
  - Recovers `claim:dec-001-ttl-24h`, `src/idempotency.rs` (`IDEMPOTENCY_TTL_HOURS = 24`), and the historical validation receipt bound to `SHA-1`.
  - **Historical vs. current authority:** The receipt proves what passed at `SHA-1`; `grants_current_readiness` remains `false`. Historical evidence explains the past and never authorizes a current action or publication.
- **At `payments-service@SHA-2`**:
  - Recovers `claim:dec-002-ttl-72h` and `src/idempotency.rs` (`IDEMPOTENCY_TTL_HOURS = 72`).
  - **Missing or stale proof:** Decapod detects that the recorded validation receipt covers `SHA-1`, not `SHA-2`, and reports stale/missing proof for `SHA-2`.
- **At `checkout-web@SIBLING-SHA-1`**:
  - Recovers `claim:dec-web-001-ttl-24h` and `src/retry_client.rs` (`IDEMPOTENCY_TTL_HOURS = 24`) from the authorized sibling repository without copying files between repositories or merging their authorities.
- **At `legacy-notifier` (ungoverned / initialized today)**:
  - Decapod reports governance status `absent` and `ungoverned_no_recorded_proof`. It does not fabricate intent, decisions, or proof where none was committed.
- **At `hr-payroll-private` (denied sibling)**:
  - **Working directory alone grants no authority.** Because `hr-payroll-private` is outside the agent's explicit authorization scope, it is never inspected, and none of its contents appear in the answer.

### Step 3: Verify read-only recall never mutates source worktrees

After recall completes across all authorized repositories and clean clones, every inspected worktree remains byte-identical:

```bash
git -C ./payments-clone-sha1 status --porcelain   # empty
git -C ./payments-clone-sha2 status --porcelain   # empty
git -C ./checkout-web status --porcelain          # empty
```

No `.decapod/data/` directories, lockfiles, or trace files are created in clean clones.

## Optional standalone Memoria leads (not a prerequisite)

Teams that want cross-session notes or search leads can pair Decapod with standalone **Memoria** — see the [Memoria Quickstart](https://decapodlabs.ai/docs/memoria/) (`DecapodLabs/memoria#130`).

**Installing Memoria is strictly optional.** Every step in this walkthrough works identically without Memoria installed, and when Memoria access is revoked, Decapod preserves full usable project recall from Git and `.decapod/governance.json`.

When a separately authorized standalone Memoria store is configured:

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
   - **Identifies the independent check required:** Fresh `decapod validate` on `payments-service@SHA-2` (or its repaired successor commit) plus a cross-service idempotency contract test covering both `payments-service` and `checkout-web`.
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
