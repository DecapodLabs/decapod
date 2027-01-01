# Error Recovery

Decapod uses deterministic error messages and recovery guidance. Treat these as **Operational Instructions**, not just failure reports.

## Process Exit Status

| Status | Meaning | Recovery Path |
|---|---|---|
| `0` | Operation succeeded. | Continue to the next governed action. |
| `1` | A Decapod domain, validation, configuration, session, I/O, or storage operation failed. | Inspect the typed message or structured result and follow its recovery guidance. |
| `2` | CLI syntax was rejected before the operation ran. | Consult the command contract or `--help`, correct the invocation, and retry. |
| `127` | The calling shell could not find a command. | Install or select the required executable; Decapod does not emit this status for its Rust domain errors. |

Do not infer a distinct process status for configuration, authentication,
not-found, or conflict errors. Current domain errors use status 1. Use structured
output when a caller must distinguish failure kinds.

## Common Error Patterns

### Agent-owned cloud connection

Use the checked-in Cloud configuration and the Git remote of the originating
checkout. The repository administrator establishes repository authority once.
Continue the contributor's original request through the managed connection and
reuse its current trusted session. On `onboarding_pending` with
`authorization_url`, share the validated GitHub sign-in link, then run
`decapod cloud login` every two seconds for up to five minutes. Resume the
originating action as soon as authorization succeeds. Preserve an incomplete
flow for later continuation. Keep private session, PKCE, polling, and refresh
material out of chat and Git.

An interrupted one-time exchange remains uncertain. Follow `restart_required`
using `decapod cloud login --restart`, share the fresh browser link, and resume
normally. Preserve the task and its operation ID. Account confirmation can be
retried with the saved session. If the service reports that the repository
administrator must act, retain the original work and surface the reason once.

For a cloud `todo add` handoff, retain the returned `operation_id`. After login,
repeat the original arguments with that same `--operation-id`; a fresh add is
not a retry. Login continuation never proves the task was created.

### Corrupt local `decapod.db` (`database disk image is malformed`, `#2720`)

Do not hand-edit `.decapod/data/decapod.db` with `sqlite3`, `rm`, or custom
scripts (`INV-STORE-BOUNDARY`). First inspect read-only via
`decapod data database inspect` and `decapod todo journal verify`.

When corruption prevents creating a todo or worktree, a local repository owner
on the canonical protected `local`-backend checkout (`main`/`master`) with
`DECAPOD_AGENT_ID` unset can run Decapod's direct operator recovery CLI:

```bash
decapod data database verify
decapod data database recover --preserve-original-at .decapod/data/decapod.db.corrupt-archive
```

The archive path must be unused and reside directly inside `.decapod/data/`
(sharing the active `decapod.db` parent directory). Dactyl's secure logical
dump/reload primitive is supported on Linux and Android (on macOS/non-Linux,
run the released Linux `ghcr.io/decapodlabs/decapod:v<ver>-debian` container
with the repository mounted, since native non-Linux returns typed
`secure_recovery_unsupported` without modifying data). After recovery, verify
cleanly with `decapod data database verify` and `decapod data database inspect`.

### Interrupted runtime checkpoint or projection write

Inspect `todo journal verify` or `govern workunit journal-status --task-id <id>`
in the owning store/workspace. Preserve the operation ID, observed generation,
predecessor and digest evidence. Journal commit precedes manifest publication,
so an I/O error does not prove that the operation rolled back.

Use the domain recovery command only after reviewing its current-state
precondition. It restores exact recorded bytes and refuses divergent live
state. Do not hand-edit SQLite, the manifest, or a receipt to erase the conflict.
A legacy baseline cannot reconstruct missing earlier custody. After recovery,
resume still has to prove current source and authority; repair drift and obtain
fresh proof through normal governed operations instead of relabeling old proof.

`ARTIFACT_DURABILITY_UNCONFIRMED` means the new complete file may already be
visible, but syncing its parent directory failed. Retain the file and journal,
inspect their hashes, and retry supported recovery after fixing the filesystem
problem. The failure is neither a success receipt nor a rollback receipt.

### Completed TODOs with missing verification evidence

`PROOF_HOOK_FAILED` means a completion claim lacks current accepted proof; a
historical green PR is not automatically a Decapod verification baseline.
If full validation was recorded for the original candidate, inspect that exact
SHA and complete or repair the original task through historical verification:

```bash
decapod qa verify commit <full-candidate-sha>
decapod todo done <task-id> --validated --commit <full-candidate-sha>
```

This path verifies the original task and ownership lineage plus integration into
the accepted branch. It does not revalidate a stale pre-merge workspace, create
another pending PR or borrow another agent's workspace. It preserves the
completion timestamp of an already-done task. A changed contract, incomplete
lineage or unproven integration remains a blocker. Inspect the actual record;
do not substitute the merge SHA for the candidate SHA that was validated.
If the accepted objects are absent locally, fetch the accepted branch through
the normal governed VCS path and retry the original command. This version's
integration observer supports public GitHub HTTPS; private-repository integration
requires a future supported transport. Squash/rebase integration must preserve
the complete candidate tree in the bounded accepted history, not merely the
task's patch. A new lease generation, including renewal, invalidates the old
task binding and requires fresh proof.

If no durable full record exists, historical completion is unavailable. Older
temporary proof directories and prerequisite receipts are not silently promoted.
For multiple completed tasks without captured artifacts, select current files
relevant to each task and use the explicit batch capture path:

```bash
decapod qa verify recover --artifact <todo-a>=path/to/file --artifact <todo-b>=path/to/other-file
```

Repeat `--artifact TODO_ID=FILE` for each relevant file. Recovery identifies
missing inputs before running validation or changing proof rows. Tasks outside
the unverified completed batch are rejected, and additional task proof obligations
cannot be silently replaced by a validation-only baseline. Existing valid file
baselines can be revalidated without an explicit artifact argument.

Recovery hashes the supplied current material before executing real validation,
defers only the selected batch's own aggregate proof-admission check, and leaves
all other governance, source, execution and publication checks in force. A failing
snapshot is never accepted. Task/revision/baseline races, changed files or changed
validation epochs abort the write. Captured evidence remains `CLAIMED` until the
final aggregate validation and per-task artifact checks pass atomically.

The original completed status, completion timestamp, revision and prior event
history remain intact. Recovery events retain the previous proof fields and mark
fresh captures as current material: this does not recreate missing historical
proof or establish what passed when an old PR merged. An interrupted final phase
leaves explicit pending proof that can be retried. `prune` remains a separate
intentional reopen operation, not a prerequisite for this recovery path.

If validation still fails after the exact proof-admission exemption, inspect its
underlying blockers; resolve missing plans, native publication receipts, provider
access or actual failing checks through their own supported recovery paths.
Scoped recovery diagnostics (`qa verify recover --json` and
`qa verify regen <id> --json`) distinguish:

- `VALIDATION_LEASE_TTL_LOW` on `stderr` is an advisory warning when the active
  lease TTL is shorter than the default readiness timeout budget; it is not a
  failure blocker and does not indicate stale task history on its own.
- `VALIDATION_SESSION_TTL_LOW` on `stderr` is an advisory warning when the
  authenticated Local checkout session has less time remaining than the
  validation budget; it is not a failure blocker on its own. Inspect the
  effective custody horizon (`usable_horizon` in `decapod workspace diagnose --json`,
  `decapod todo claim`, and `decapod todo renew --heartbeat`) and run
  `decapod session renew` before expiry to extend the checkout session without
  resetting task custody. If a checkout session expires or is revoked before
  proof archival, archival refuses with `VALIDATION_HISTORY_PERSIST_FAILED` /
  `TASK_LEASE_EXPIRED_OR_RELEASED` while preserving recoverable work and active
  peer-worktree custody; re-acquire the session (`decapod session acquire`),
  reclaim task custody (`decapod todo claim --id <task-id>`), and revalidate
  the exact source and accepted base under current custody.
- `EXECUTION_STATE_CHANGED` with its concrete subcode (`EXECUTION_POLICY_CHANGED`,
  `EXECUTION_TASK_CUSTODY_CHANGED`, `EXECUTION_MATERIAL_CHANGED`,
  `EXECUTION_PLAN_OR_INTENT_CHANGED`, or
  `EXECUTION_GOVERNANCE_OR_TRAJECTORY_CHANGED`): after recording an independent
  policy approval (for example `#1738`) or extending an active claim with
  `decapod todo renew` (which increments `lease_generation` on the active task),
  refresh the bound workunit or trajectory execution checkpoint without rewriting
  Git commits:
  `decapod govern workunit checkpoint --task-id <active-task-id> --operation-id <unique-id>`.
- `VALIDATION_HISTORY_TASK_STALE` and `VALIDATION_HISTORY_TASK_UNBOUND` subcodes
  (`TASK_PROOF_PLAN_MALFORMED`, `TASK_PROOF_PLAN_EMPTY`,
  `TASK_HISTORY_CHECKPOINT_MISSING`, `TASK_LIVE_JOURNAL_DRIFT`,
  `TASK_LEASE_EXPIRED_OR_RELEASED`, `TASK_CHRONOLOGY_RESTORED_OR_GAPPED`,
  `TASK_LIFECYCLE_CUSTODY_CHANGED`, `TASK_CUSTODY_REACQUIRED`,
  `TASK_EXCLUSIVE_CUSTODY_REQUIRED`, `TASK_JOURNAL_INCOMPLETE_HISTORY`): single-task
  validation custody only checks the active candidate task journal, so unrelated
  uncheckpointed historical tasks flagged by `todo journal verify` do not block
  recovery; use `decapod todo journal checkpoint` to checkpoint live state
  non-destructively while preserving completion timestamps.
- `INCOMPATIBLE_NATIVE_EXECUTABLE` (plus `MISSING_PLATFORM_EXECUTION` /
  `INCOMPATIBLE_TARGET_EXECUTOR`): a native `repo.pr-readiness.v1` check points
  to an executable built for another OS or binary format (for example a Mach-O
  tool configured on a Linux validator, or an ELF tool on macOS). Run
  `decapod validate --format json` to read the sanitized check name, path,
  detected format, and expected host format, and declare per-platform
  `[proof.repository_contract.executions.<check>.platforms.<platform>]` blocks
  in `.decapod/config.toml`.

#### Completed machine-only operational tasks without a repository artifact

When an unrelated completed operational task (`status = 'done'`) changed machine
or host state rather than repository files, `decapod validate` stops with
`PROOF_HOOK_FAILED` and `qa verify recover` requires `--artifact TODO_ID=FILE`.
Decapod does not admit external or user-confirmed evidence without a repository
file as `VERIFIED` (`todo done --validated` and `qa verify recover --artifact`
require hashed repository `file_artifacts`, and `todo done --validated --commit`
verifies immutable repository commits in Git history). Do **not** point
`--artifact` at an unrelated repository file or run `qa verify prune` (which
clears `completed_at` and reopens the task to `open`).

To preserve the operational task as historically unverified while allowing a
separate code candidate to complete full validation:

1. Record the operational evidence or operator confirmation in task context
   (`decapod todo comment --id <ops-id> --comment "<machine-state repair evidence; historically unverified, no repo artifact>"`).
2. Obtain an independently authenticated human decision for `task.archive`
   (inspect the exact decision subject with `decapod govern policy grant --command
   task.archive --path <ops-id> --task-id <ops-id> --format json`, present the
   bounded decision gate to a maintainer, and consume the resulting verified
   decision receipt via `decapod govern policy consume`) before running
   `decapod todo archive --id <ops-id>`.
3. Archiving transitions `status` from `done` to `archived` while keeping
   `completed_at`, the `CLAIMED` / unverified `task_verification` state, and
   append-only `task.done` + `task.archive` events intact. Because `PROOF_HOOK_FAILED`
   checks only `status = 'done'`, the separate code candidate can then complete
   full `decapod validate` without fabricating verification evidence.

### `TODO_PROJECTION_MISSING`

`govern plan check-execute` found no selected todo in the store named by the
diagnostic, after its plan intent check passed. This is a typed coordination
failure (`kind: coordination_projection_missing`, `execution_ready: false`),
not `NEEDS_HUMAN_INPUT`. It does not prove the todo is absent in another control
plane, that ownership is available, or that later phase/scope checks passed.
Database read failures remain storage errors, not missing-projection evidence.

1. Preserve the incoming prompt, current context, approved plan, scope, and proof
   expectations. Record the diagnostic's todo IDs, project/store paths, and the
   discrepancy through `decapod govern trajectory record --run-id <run-id>
   --evidence "<coordination discrepancy and observed evidence>"`.
2. Run `decapod todo get --id <id>`, `decapod todo claim-status --id <id>`, and
   `decapod workspace status` from the intended control plane. For work created
   in the protected root, inspect the original claim there without doing product
   work on that branch. Verify the task, agent ownership, lease, and collision
   state; a missing row is not evidence of a free claim. Resolve an actual
   conflict through serialization or governed handoff.
3. If running from the wrong checkout, use `decapod workspace ensure` from the
   original control plane after confirming its claim, and enter the reported
   workspace. For a stale private container snapshot, inspect workspace/container
   status before retrying the supported workspace/container preparation path.
   Do not manually copy or edit databases, fabricate a duplicate todo to silence
   the error, or use `todo rebuild` as a cross-store import: it cannot supply
   history absent from the selected store.
4. Rerun `decapod govern plan check-execute --todo-id <id>` inside the execution
   workspace, then the relevant validation/proof checks. Continue once the
   applicable gates pass. Work independent of the blocked coordination may
   continue when its own ownership and execution gates are already satisfied.
5. If the original coordination state is unavailable or supported recovery does
   not restore it, report that concrete blocker and preserve the evidence. Do
   not claim execution readiness or ask the human to restate known intent.
   Ask for clarification only when request meaning, scope, or proof expectations
   are genuinely ambiguous; approval and ownership conflicts remain real gates.

### Explicit transfer between local control planes

A Git fetch retains source and authored governance but does not import task
records. `todo journal restore` uses only checkpoints already in the selected
datastore. `context.bundle.import` imports context, not custody.

After installing an independently accepted controller with task-transfer support,
the source agent runs in the original repository/control plane:

```bash
decapod todo yield --id <original-task-id> --reason "Explicit transfer to <receiver>"
decapod todo transfer export --id <original-task-id> --to <receiver> --output <absolute-private-file>
```

Use the original yielding agent's session/identity. Export requires no remaining
owners and a complete current journal; connected tasks need a separately reviewed
closure and are refused. The source records an irreversible local seal before
artifact publication. It cannot be reclaimed, edited or completed through the
task mutation boundary after sealing. If file publication fails, use the reported
transfer ID with `todo transfer recover` and a new output path; do not export again.
No unrelated task or session state is included. Task text/history may itself be
sensitive, so review and transmit the artifact privately outside Git.

The receiver fetches the original source commit and imports in the same GitHub
repository, using its own session/identity:

```bash
decapod todo transfer import --input <absolute-private-file> --expected-digest <sha256:digest-from-source> --accept-source-transfer
decapod todo claim --id <original-task-id>
decapod workspace ensure --branch <preserved-task-branch>
```

The digest must come from the authenticated source/operator handoff, not merely
from hashing an untrusted received file. `--accept-source-transfer` declares that
the operator verified source yield/export and receiver binding. These local
identities are self-declared; a hash is not a signature or proof of source liveness.
All cooperating source writers must use a controller that understands the seal.
The protocol cannot prevent an older executable, privileged writer or disconnected
clone from continuing. Enforcing global exclusive custody requires an independently trusted
online authority, which this local mechanism does not supply.

Import rejects any existing task ID/hash/history, replay, wrong receiver/origin,
malformed or incomplete checkpoint chain, oversized artifact, or absent source
commit. Source event sequences remain nested provenance in the canonical TODO
event; they are not renumbered into local observations. Identity, intent, source
revision and proof bytes remain visible historically. Current proof is cleared
and the destination revision advances. Orientation, capsule/workunit setup and
full validation must be regenerated before execution/publication gates can pass.
This supported transition does not waive `TODO_PROJECTION_MISSING`.

### `Conflict("TODO already claimed")`
- **Reason:** Another agent instance is working on this task.
- **Protocol:** **STOP**. List other tasks with `decapod todo list` and select an unclaimed one.

### `ValidationError("AGENTS.md missing")`
- **Reason:** The repository has been corrupted or not initialized.
- **Protocol:** Run `decapod init` to restore the mandatory agent entrypoints.

### `RiskGate("Action requires approval")` / `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` / `ACCEPTED_BASE_VERIFIER_FAILED`
- **Reason:** Either a repository contract transition weakened an accepted obligation / has stale reviewed digests (`ACCEPTED_REPOSITORY_CONTRACT_CHANGED`), a modified verifier failed Pass 1 against the accepted-base verifier overlay (`ACCEPTED_BASE_VERIFIER_FAILED`), or an externally enforced access/policy boundary blocked an action.
- **Protocol:** Decapod imposes ZERO mandatory human authorization ceremonies (no WebAuthn, Touch ID, passkeys, maintainer PR-review ceremonies, or privileged human CLI sessions) in the autonomous engineering lifecycle (#2294, #1949). For repository contract or dual-root verifier failures, autonomously reconcile `reviewed_sources_digest` / `reviewed_commands_digest`, restore any weakened accepted checks, executions, coverage, targets, or immutable boundaries, or repair candidate code failing the accepted-base verifier, checkpoint, and rerun `decapod validate`. Stop only for an externally enforced access/permission denial, protected-path boundary, or irreducible requirement conflict. Non-weakening `.decapod/config.toml` proof reconciliation (reordering or adding commands, refreshing `reviewed_sources_digest` / `reviewed_commands_digest`) is kernel-admissible through `decapod action write` without a scoped approval (#2594). A transition that cannot be proven monotonic, such as replacing an accepted verifier whose runner is missing, returns `POLICY_TRANSITION_DECISION_REQUIRED` with one `decapod.policy-transition-decision-request.v1` JSON object. Present that request to an independent maintainer, consume the signed decision with `decapod govern policy consume --receipt <file>`, and rerun `decapod validate` on the unchanged candidate. Never self-sign, and do not loop on an unchanged blocker.

#### Choosing between a 2-step monotonic fixture-pin PR vs. a genuine `#2818` Layer B contract transition (`ACCEPTED_BASE_VERIFIER_FAILED`)
- **2-step monotonic fixture-pin PR (ZERO `#2818` ceremony needed):** Use this path when hardening a fail-closed check trips Pass 1 (`ACCEPTED_BASE_VERIFIER_FAILED`) **only** because an existing accepted-base test fixture omitted a backwards-compatible field (for example, adding stricter schema/contract validation when older base test fixtures did not populate a new optional or backwards-compatible field, while the candidate preserves the accepted behavior):
  1. **Step 1 (Fixture Pin PR):** Open and merge a small, purely monotonic PR that populates/pins the backwards-compatible field in the existing base test fixture(s). Both Pass 1 and Pass 2 pass cleanly with zero `#2818` contract-transition ceremony.
  2. **Step 2 (Fail-Closed Enforcement PR):** Rebase onto the updated accepted base and land the fail-closed check. Pass 1 now evaluates against the pinned base fixture and passes cleanly.
  - **Whole-package test compilation boundary (`#2871`):** For Go and analogous whole-package test compilers, if a candidate adds a net-new `*_test.go` file referencing helpers introduced in a modified `*_test.go`, Pass 1 (`accepted_base_verifier_overlay`) must evaluate only accepted-base test files against candidate production code (excluding net-new candidate-only `*_test.go` files per `#2871`) rather than treating a Pass 1 overlay compilation error as a Layer B contract break.
- **Genuine `#2818` Layer B contract transition (independent maintainer approval required):** Use this path **only** when an intentional bug fix, behavioral change, or forward schema migration genuinely collides with exact-count or pre-fix assertions in the accepted-base verifier suite that cannot be made monotonic through a Step 1 fixture pin:
  1. Never self-approve, forge a receipt, or weaken unrelated tests.
  2. Obtain independent maintainer approval bound to the exact `transition_id`, `accepted_base_sha`, and retired verifier SHA-256.
  3. Prefer `#2882`'s zero-CLI human approval channels rather than asking humans to run terminal `openssl` or CLI key-management commands:
     - **Pre-PR GitHub Issue Maintainer Approval (`--github-issue <N>`):** Consume an authenticated maintainer/owner approval recorded on the tracked GitHub issue referencing the exact `transition_id`, `accepted_base_sha`, and retired verifier SHA-256 — unblocking `decapod validate` before PR creation without violating Rule 7.
     - **1-Click Browser / Darkmatter Touch ID (WebAuthn) Approval (`#2882`):** Present the exact retired verifier diff and `transition_id` for 1-click passkey approval using enrolled `webauthn_keys`, preserving all `#2818` anti-self-approval invariants.

### `LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD` / `ENTRYPOINT_COMMIT_DISCIPLINE: TIMEOUT_UNDER_LOAD` / `AUTHORING_CHECKOUT_UNVERIFIED: TIMEOUT_UNDER_LOAD`
- **Reason:** Local `cargo fmt --all -- --check` preflight, immutable Git `cat-file` inspection (`#2901`), or `observe_checkout()` `git worktree list --porcelain -z` verification (`#2908`) timed out under ambient host CPU contention or concurrent containerized VirtioFS I/O (for example, when 50+ registered worktrees exist on a VirtioFS mount). This is distinct from confirmed formatting drift (`LOCAL_PREFLIGHT_FMT_FAILED`), entrypoint tampering (`entrypoint ... is not its canonical Decapod template`), or genuine checkout mutation (`AUTHORING_CHECKOUT_CHANGED`), yet remains strictly fail-closed (`INV-BOUNDED-VALIDATE`): timeouts never pass or verify a checkout.
- **Protocol:**
  1. Serialize concurrent validations with `decapod validate --wait-for-slot` (or export `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS=1`).
  2. When `git worktree list --porcelain -z` times out under VirtioFS contention, reclaim stale merged worktrees with `decapod workspace prune-merged` (preview first with `--dry-run`).
  3. If the host or container VirtioFS mount remains heavily loaded, raise the bounded timeout via `DECAPOD_LOCAL_PREFLIGHT_FMT_TIMEOUT_SECS` (clamped to `[5, 300]` seconds), `DECAPOD_GIT_CAT_FILE_TIMEOUT_SECS` (clamped to `[15, 300]` seconds), or `DECAPOD_OBSERVE_CHECKOUT_TIMEOUT_SECS` (default `15s` native / `45s` inside containers or under load, clamped to `[15, 180]` seconds; `0` or invalid values never disable the bound).
  4. Re-run `decapod workspace attach` or `decapod validate` without bypassing checkout, formatting, or entrypoint commit-discipline checks.

### `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT`
- **Reason:** In a `canonical_local_target = true` repository (`#2682`), local `refs/heads/<target>` and fetched `refs/remotes/origin/<target>` differ and local `<target>` is **not** strictly behind `origin/<target>` (either `local_ahead_of_origin` or `diverged`). When local `<target>` is strictly behind `origin/<target>`, Decapod resolves `origin/<target>` read-only without mutating the root checkout (`INV-ROOT-ISOLATION`); when local is ahead or diverged, Decapod fails closed to prevent silent authority drift.
- **Protocol:**
  1. Do **not** mutate the root checkout from inside an agent worktree (`INV-ROOT-ISOLATION`).
  2. Inspect the reported `refs/heads/<target>` and `refs/remotes/origin/<target>` OIDs and drift classification (`local_ahead_of_origin` vs `diverged`).
  3. Reconcile the canonical local target branch with its remote outside agent worktrees (or rebase onto the reconciled accepted base), then re-run `decapod validate` or `decapod todo done --validated --commit`.

### `WorkspaceError("Dirty tree")`
- **Reason:** Uncommitted changes exist in a directory where a worktree is being created.
- **Protocol:** Commit or stash your changes before running `workspace ensure`.

### `OVERRIDE_DUPLICATE_DIRECTIVE`
- **Reason:** `.decapod/OVERRIDE.md` contains the same registered directive section more than once.
- **Protocol:** Combine the policy into one generated directive section's fenced source block, then re-run the command. Decapod applies none of the ambiguous override unit.

### `OVERRIDE_MALFORMED_DIRECTIVE`
- **Reason:** A non-empty Markdown body appears beneath an H3 that claims a Decapod directive namespace but is not an exact current registered directive ID. Empty retired generated sections are migration-compatible and ignored.
- **Protocol:** Move the body to the appropriate current generated directive section, or make the heading ordinary prose that does not claim the Decapod namespace. Nested non-directive headings are valid override content.

### `OVERRIDE_UNCLOSED_BODY_FENCE`
- **Reason:** A generated directive subsection begins a four-or-more-backtick documentation body but does not close it.
- **Protocol:** Close the source block with at least the same number of backticks. Keep nested examples shorter than the outer fence, then re-run validation.

### `LEGACY_EVENT_CONFLICT`
- **Reason:** A one-shot legacy JSONL migration record reuses an event ID whose payload differs from canonical SQLite evidence.
- **Protocol:** Preserve both artifacts and request human review. Decapod does not guess which event is authoritative or continue with a partial import. After a successful import the JSONL file is retired under `.decapod/data/.retired-jsonl/` and is never runtime authority.

### Live legacy JSONL under `.decapod/data/`
- **Reason:** A historical event log file is still present in the live data directory (not yet imported/retired).
- **Protocol:** Run `decapod activate` (or any path that runs migrations). Decapod imports into `decapod.db` and moves the file to `.decapod/data/.retired-jsonl/`. Do not hand-edit or re-create JSONL ledgers as dual authority.

### Missing task commitment lineage

Use the installed release that includes the task commitment recovery migration,
then run `decapod activate` in the affected repository. It derives the missing
commitment from the canonical successful task creation event. If recovery finds
the commitment event and reports a projection gap, use the authorized
`decapod data federation rebuild` path and repeat normal validation.

### `LEGACY_EVENT_PAYLOAD` / federation rebuild wiped `node_type` or titles
- **Reason:** Older pre-0.95 one-shot imports copied a full event envelope into `events.payload` instead of the inner domain object. Runtime authority is **only** `.decapod/data/decapod.db`. Replay then reads `node_type`, `title`, and edge endpoints as absent, which can make `federation.rebuild_determinism` diverge and turn the lineage gate red after rebuild.
- **Automatic recovery:** Current Decapod repairs double-wrapped federation payloads on activate/migration (`federation.events.unwrap_legacy_payload.v001`) and again as defense-in-depth during `decapod data federation rebuild`. Replay normalizes known legacy shapes through one shared boundary before projection. Rebuild always reads the `events` table (`stream = 'federation'`), not a live JSONL log.
- **Protocol:**
  1. Do **not** edit `.decapod/data/decapod.db` by hand and do **not** disable approval governance as a workaround.
  2. Run `decapod activate` (or any path that runs migrations) so the unwrap repair commits, then `decapod data federation rebuild`.
  3. Rebuild is transactional: either the full repaired log is replayed into a valid projection and committed, or the pre-rebuild projection is preserved.
  4. Verify with `decapod validate --projections`. Confirm `federation.rebuild_determinism` is green and that a second rebuild makes no further semantic change.
- **If repair aborts:** The error names the event ID and reason (type/identity mismatch, non-object payload). Preserve the store and request human review; partial unwrap is never committed.

### `container_cgroup_permission_denied` and `container_invalid_cgroup_parent`
- **Reason:** Rootless Podman (`cgroupfs` manager on cgroup v2 without a user systemd instance) or the OCI runtime (`crun`/`runc`) could not create or configure the container cgroup under `/sys/fs/cgroup` (e.g., `cannot set limits without cgroups: create /sys/fs/cgroup/...: Permission denied`), or an explicit `--cgroup-parent` / `DECAPOD_CONTAINER_CGROUP_PARENT` value failed fail-closed validation. This is distinct from `container_workspace_permission_denied`, which covers workspace directory or Git lockfile ownership failures.
- **Protocol:**
  1. Do **not** disable cgroups or relax `--cpus`, `--memory`, or `--pids-limit`.
  2. Supply a validated delegated cgroup v2 parent whose `cgroup.subtree_control` enables `cpu`, `memory`, and `pids` via `--cgroup-parent /<delegated-path>` (or `DECAPOD_CONTAINER_CGROUP_PARENT=/<delegated-path>`), or place the calling process inside a delegated cgroup v2 subtree so local rootless Podman `cgroupfs` auto-detection selects it.
  3. Omit the `/sys/fs/cgroup` mount prefix when passing a cgroup hierarchy path, and never use `..`, `.`, trailing slashes, whitespace, control characters, or shell metacharacters (invalid inputs fail closed with `container_invalid_cgroup_parent` before touching the runtime).
  4. Re-run the `decapod auto container run` command; if the host has not delegated a writable cgroup v2 subtree with `cpu`, `memory`, and `pids` controllers, request that host delegation from the operator.

## General Strategy

### Invalid governance document or legacy claim ledger

`.decapod/governance.json` owns tracked governance; Health Engine claims and proof
events remain in `.decapod/data/decapod.db`. Never repair either authority by hand.
For valid legacy split files, use `decapod govern artifacts migrate` (or the
compatible `inventory --compact`) to preserve their semantics in the single document.
A malformed document or conflicting legacy authority fails closed; preserve it
and use the supported recovery path or ask a maintainer.

`GOVERNANCE_UNARCHIVED_WORK` means a new-PR boundary would discard state that Git
cannot recover. Preserve that work before `begin-pr`; do not infer acceptance or
remove obligations. `GOVERNANCE_UNSTAGED_MATERIAL` means code/spec changes must be
staged before recording a checkpoint. After checkpointing, stage governance.json
and commit. Publication refuses a missing checkpoint before auto-commit, and a
later checkpoint cannot retroactively prove an earlier uncheckpointed commit.

`GOVERNANCE_CHECKPOINT_ID_CONFLICT` means an existing ID already records different
material, summary, or proof references. The rejected call leaves that checkpoint
and governance document unchanged. Preserve the old record, stage current work,
and record a new checkpoint ID before committing. An identical retry with the
same material and summary and the same proof-reference set is a no-op. Do not
rewrite a published commit or remove prior records to reuse its ID.

`Trajectory artifact hash mismatch` after a Git 3-way merge (`MERGE_HEAD`
present) means line-based merging mixed `.decapod/governance.json` trajectory or
custody fields across two commits. Do not hand-edit hashes or clear failed
checks. Run `decapod govern artifacts reconcile-merge`, which reads only the
immutable Git parents (`HEAD`, `MERGE_HEAD`, `merge-base --all`), refuses
unaccepted conflicting-PR authority (`GOVERNANCE_MERGE_AUTHORITY_CONFLICT`) or
conflicting check proofs (`GOVERNANCE_MERGE_PROOF_CONFLICT`), preserves complete
active journal history and failed/missing proof states, and writes a valid
canonical document ready for a follow-up checkpoint before committing the merge.

#### Stale reflection (`REFLECTION_CONTEXT_CHANGED`)

Recording a spec review can invalidate an earlier `proceed` even under the
same active claim. If `decapod govern plan check-execute` reports
`REFLECTION_CONTEXT_CHANGED`, inspect the journal without spending a round.

```sh
decapod govern plan reflect --status --format json
```

For `state=stale`, execution stays blocked. Check custody and read
`resume_handle.remaining_rounds`.

- With rounds left and the same valid claim, review the changed context and
  re-query using a new submission ID and `resume_handle.expected_token`.
- With zero rounds left, stop. A fresh submission with the latest token under
  that claim can only record a terminal `budget_exhausted` stop. The read-only
  check leaves the journal stale. Preserve the work and existing receipts as
  described below and ask an independent human for direction before starting a
  fresh governed task. You need not submit again to preserve the stale journal.

#### Terminal reflection (`REFLECTION_BLOCKED`) with uncommitted governed work

`decapod govern plan check-execute` reports `REFLECTION_BLOCKED: <reason>`
when the last round itself blocked execution, including
`obligations_regressed` or `budget_exhausted`. If a new submission after a
successful final round recorded a separate budget stop, the check reports
`REFLECTION_BUDGET_EXHAUSTED`. In headless mode that submission exits 42 with
`disposition=blocked`, `reason=budget_exhausted`, `terminal=true` and
`required_authority.independent_human_required=true`.

A later operator authority grant does not unlock
the exhausted reflection journal or act as validation proof, and `begin-pr`
cannot run on that branch either before commit (`GOVERNANCE_UNARCHIVED_WORK`)
or after committing an unmerged workbranch (`GOVERNANCE_PR_NOT_ACCEPTED`).

Recover non-destructively without resetting the original reflection budget or
bypassing execution and checkpoint gates:

1. Preserve the reflection journal and uncommitted authored edits on
   the stopped work branch (`git add -A -- ':!.decapod/governance.json'`,
   `decapod govern artifacts checkpoint --id <wip-id> --summary "Preserve reflection and WIP without proof"`,
   `git add .decapod/governance.json`, `git commit`). Leave that stopped
   branch unmerged so its receipt and round budget remain immutable.
2. Once an independent human directs a follow-up, create a new task
   (`decapod todo add` and `decapod todo claim`) and
   start a fresh isolated workstream from the accepted base
   (`decapod workspace ensure --branch agent/<agent>/<new-task>-<topic>`), which
   seeds a new `.decapod/governance.json` without copying the stopped branch's
   `sections.plan.reflection`.
3. Port only the non-governance authored edits onto the new branch
   (`git checkout <stopped-commit> -- <authored paths>`; never copy
   `.decapod/governance.json`).
4. Re-initialize and approve the plan under the subsequent operator authority
   (`decapod govern plan init`, `decapod govern plan approve`), record custody
   referencing the stopped commit in `decapod govern trajectory record`, verify
   execution admission with `decapod govern plan check-execute --todo-id <new-id>`
   (authority admits execution only, never completion proof), checkpoint, commit,
   and run `decapod validate`.

### Orphan broker audit entries (`data broker verify`)

`data broker verify` checks audit lifecycle evidence, not SQLite structural
integrity. A pending entry without terminal evidence does not establish whether
the underlying write committed. Do not retry that write blindly.

1. Inspect `decapod data broker verify` and `decapod data broker audit` to identify
   the pending event ID and its `writer_liveness` classification (`active`,
   `stopped`, or `unknown`). New `pending` events record `writer_pid`,
   `writer_start_id`, `writer_boot_id`, `writer_host_id`, and `writer_pid_ns`;
   an old timestamp or bare PID check alone never proves writer termination.
2. Preview `decapod data broker repair --event-id <id> --reason "<why the writer is stopped>"`.
   The command refuses active writers (`writer_liveness: "active"`), unknown
   targets, and entries already completed by a normal terminal event. For
   historical/legacy events lacking provenance or cross-host/unverifiable
   incarnations, preview succeeds and reports `writer_liveness: "unknown"` with
   `human_review_required: true`.
3. Apply that same command with `--apply` to append an abandonment acknowledgment.
   When `writer_liveness` is `stopped`, `--apply` succeeds directly; when
   `writer_liveness` is `unknown`, `--apply` fails closed unless human review
   confirms the writer has stopped and passes `--acknowledge-unknown-writer`.
   The original pending record remains, the reason and actor are recorded, and
   the original data outcome remains `unknown`. Repair targets exactly one event,
   even when other pending entries share its intent or correlation identifier.
   Repeating an applied repair returns `already_abandoned` without duplicating
   the acknowledgment. Applying uses normal session and mutation-policy gates.
4. Re-run `decapod data broker verify`, then the originally failing governed
   command. Clearing audit divergence does not prove datastore health or recover
   the original operation's state.

For a malformed SQLite image, corrupt index, an unsupported repair, or an older
release with no `broker repair` command: **stop and escalate to a human/maintainer**.
Raw `sqlite3`/`sqlite`, `PRAGMA`, `REINDEX`, and direct database file edits,
copies, moves, or replacement are never authorized by a failed governed command.
Do not infer database health from broker verification or the doctor's
"present and accessible" check. Preserve the reported error and use a supported
human-directed recovery path; audit abandonment does not repair corruption.

### `SPEC_REFRESH_AUTHORED_CONTENT_LOSS`

Refresh refused a transformation that would discard authored living-spec content.
The refresh preflights all existing canonical specs before writing any spec or
manifest. Preserve the original document and escalate malformed generated
boundaries to a human/maintainer. Do not remove project obligations to make refresh
pass. Ordinary sections such as `## Proof Surfaces`, `## Verification Method`,
and project-specific evidence sections are authorable and must survive refresh.

1.  **Parse the Error:** Decapod errors are strongly typed. Look for the `kind` and `message`.
2.  **Consult the Contract:** Cross-reference the command in `command-contracts.md`.
3.  **Remediate When Supported:** Identify the violated invariant, perform the sanctioned remediation, update the affected artifact, and re-run the failed validation.
4.  **Continue the Task:** A recoverable failure means the work remains incomplete. Continue toward publication after revalidation succeeds.
5.  **Escalate Real Blockers:** Do not attempt "brute-force" argument variations. Stop for human judgment when the result is a decision gate, contradiction, unsupported remediation, or unavailable proof.

## Consumer repository readiness

`UNKNOWN_REQUIRED_PROFILE` is not repaired by copying Decapod's own profile into
a consumer. Review its actual proof contract and select `repo.pr-readiness.v1`
with explicit required local commands and `proof.repository_contract`, as described
in `config-schema.md`. `REPOSITORY_CONTRACT_REQUIRED`, `STALE_COMMAND_CONTRACT` and
source-inventory mismatches require source-grounded review and explicit declarations;
init does not auto-approve a digest. Missing tools or unsupported daemon/provider
behavior remain actionable blockers. Local proof does not claim hosted-CI coverage.

Both `init` and `init with` retain authored tracker/proof/context settings when
options are omitted, including with `--force`. Explicit flags can change those
settings. Dry-run distinguishes config.toml from scaffold documentation. Generated
GitHub validation uses full checkout history and immutable event/base/head context;
never replace those revisions with mutable branch names or omit them in CI.

## Compound Refusals & Minimal Lawful Recovery Plan (`#2011`)

When a governed operation is blocked by multiple independent requirements at
once (for example: missing/expired task lease, stale target base read, and
stale proof), Decapod computes a deterministic, bounded recovery plan under
existing authority instead of returning a single misleading first fix or
speculative `agent.init`.

- **RPC surface**: `decapod rpc --op recovery.plan` (read-only; accepts either
  canonical `predicates` + `candidates` + `binding`, or `op` + `symptoms` +
  optional `task_id` for read-only repository/worktree binding).
- **Structured error payload**: `RpcResponse.error.details.recovery_plan`
  carries the typed `decapod.minimal-recovery-plan.v1` plan on refusal
  responses (including `compound_error_response`), preserving existing
  `allowed_next_ops`, `blocked_by`, and `#1948` `FailureRecovery` fields.
- **Strict lexicographic preference**: Among valid complete authorized sets,
  Decapod minimizes authority expansion first (`none` < `scoped_local_mutation`
  < `external_authorized_retry` < `new_external_transmission` <
  `repository_permission_expansion`; `human_authority_grant` is never
  auto-selected), then minimal scope breadth, then minimal material side
  effects, then minimal step count. For small candidate vocabularies (`<= 12`),
  selection is exact exhaustive; larger graphs emit `bounded_conservative`
  without claiming global optimality.
- **Explicit dispositions & hard guardrails**:
  - `grants_authority` and `authorizes_mutation` are always `false`. A recovery
    recipe may narrow what an agent tries next; it never expands permissions,
    grants approval, or authorizes mutation.
  - `reconcile_uncertain_effect`: When any blocker has `unknown_after_send`
    status, authoritative readback reconciliation strictly precedes any write
    or retry, even if a duplicate write looks cheaper.
  - `human_authority_required`, `denied`, and `irreducible_unknown` are
    reported explicitly with uncovered predicates intact; partial repairs never
    claim completion.
  - Every plan carries exact `task`/`repo`/`actor`/`plan`/`policy`/`lease`
    binding (`binding_digest`) and explicit `invalidated_by` triggers.

### `LEGACY_TODO_RECOVERY_PENDING` / `LEGACY_TODO_RECONCILIATION`

A versioned physical retirement is prepared but not committed, or its required
source, archive, canonical state, policy or integrity cannot be established.
Preserve all inputs. Inspect `decapod todo journal reconcile-legacy` and resume
with the original `--expected-review` token only while the independently
remeasured bindings and explicit canonical grant remain valid. A missing legacy
filename alone does not prove completion. Changed canonical inputs/policy,
unknown archives, sidecars, corrupt receipts or unmatched historical layouts
block automatic recovery. V1 supports only empty input or exact canonical copies
and has no automatic cancellation/supersession path. Do not remove files,
rewrite receipt phases, replay unknown task mutations or invent a completion
claim. A committed physical retirement still requires ordinary task validation.

### `SECURITY_UNWITNESSED_MUTATION` / `SECURITY_UNRECONCILED_EXECUTION` / `SECURITY_ADVERSE_RECEIPT`

Under an accepted `host_mediated` or `oci_confined` security profile, every authored candidate change must carry an authoritative, reconciled `ActionEffectReceipt` backed by a kernel-persisted `KernelExecutionWitness` in `decapod.db` matching the exact committed file SHA-256 and minimum boundary qualification.

1. Run `decapod action status --task-id <id> --format json` to inspect which file(s) lack a causal witness or have an unreconciled/adverse receipt.
2. Re-apply each unwitnessed or post-admission-mutated file through `decapod action write --task-id <id> --path <rel> --from-file <src> --purpose "..."` (or `decapod action exec` under `oci_confined`, or the three-step RPC sequence `action.admit` -> `action.execute_confined` -> `action.reconcile`).
3. Re-checkpoint, commit the exact witnessed candidate, and rerun `decapod validate`. Do not attempt to weaken `.decapod/config.toml` or set bypass environment variables (`SECURITY_POLICY_DOWNGRADE` and `MANDATORY_DOWNGRADE_FLAG_REJECTED` always fail closed).

### `SECURITY_POLICY_DOWNGRADE` / `TAINTED_EGRESS_DENIED` / `CUSTODY_GENERATION_STALE`

- **`SECURITY_POLICY_DOWNGRADE`:** Restore `.decapod/config.toml` so `[security]`, `[custody]`, and `[governance]` meet or exceed accepted base policy. Policy weakening requires human review on the accepted target.
- **`TAINTED_EGRESS_DENIED`:** Durable flow taint (`secret_input`, `untrusted_remote_content`, `credential_material`) persists across restarts, worktrees, and handoffs. Mediated network egress stays blocked unless a human maintainer authorizes a live target-fingerprinted decision receipt that the agent consumes through `decapod govern policy consume`. Local offline work remains allowed.
- **`CUSTODY_GENERATION_STALE` / `NONCE_REPLAYED`:** Refresh live task custody (`decapod todo claim --id <id>` or `decapod todo renew --id <id>`) and issue a fresh admission request with a new nonce. Never replay a consumed admission nonce.

## Kernel Error Code Index

Use `decapod docs search --query "<ERROR_CODE>"` to jump directly to the recovery contract for any typed kernel error code.

### `VALIDATE_TIMEOUT_OR_LOCK`

Validation exceeded its liveness budget or encountered sustained datastore lock contention.

1. Inspect the active gate, active proof command, and elapsed seconds reported in the error message (and `active_gate` / `active_command` / `active_command_elapsed_secs` under `--format json`).
2. Check whether `[proof.repository_contract.executions.<name>].timeout_seconds` or `[repo.migration_validation].timeout_seconds` in `.decapod/config.toml` reflects the true command budget; Decapod derives its outer validation timeout from the configured execution budgets (bounded by `INV-BOUNDED-VALIDATE`), or you can supply an explicit override with `DECAPOD_VALIDATE_TIMEOUT_SECS=<secs>` under transient host contention.
3. If `reason_code` is `timeout_acquiring_lock`, wait for concurrent Decapod processes on `.decapod/data` to finish or inspect broker health (`decapod data broker verify`), then rerun `decapod validate`.

### `AUTHORING_ACTOR_REQUIRED`

An authoring, custody, workspace, or validation command was invoked without an explicit non-`'unknown'` agent identity (`DECAPOD_AGENT_ID` unset or `'unknown'`).

1. Inspect the recorded `task_id` and `lease_owner` printed in the error diagnostic and `resolve_hint`.
2. Verify custody (never impersonate another actor), then set and export the matching identity (`export DECAPOD_AGENT_ID="<actor>"`) or pass `--agent <actor>` on supported `todo` subcommands.
3. Re-acquire or verify your session (`decapod session acquire`) and retry the command.

### `AUTHORING_CUSTODY_STALE`

The worktree's bound exclusive task lease expired or is no longer active for the current actor.

1. If the validated candidate was already integrated into the accepted branch, complete the task using the suggested `decapod todo done --id <task-id> --validated --commit <sha>` command.
2. Otherwise renew or reclaim the task (`decapod todo claim --id <task-id>` or `decapod todo renew --id <task-id>`), rebind the workspace (`decapod workspace attach --task-id <task-id>` or `decapod workspace ensure`), and rerun `decapod validate`.

### `AUTHORING_CHECKOUT_OCCUPIED` / `AUTHORING_TASK_ALREADY_BOUND`

Another active exclusive lease currently owns the checkout or task binding.

1. Inspect active custody (`decapod workspace status` and `decapod todo claim-status --id <task-id>`).
2. Create a separate task-scoped worktree with `decapod workspace ensure --branch agent/<agent-id>/<task-id>-<topic>`, use a disjoint external worktree, or retire the prior lease cleanly before retrying.

### `STALE_SPEC_REVIEW`

The repository diff, code fingerprint, or spec body changed after the recorded spec review in `.decapod/governance.json`.

1. Inspect which canonical spec(s) drifted and update authored prose under `.decapod/managed/specs/*.md` if behavior, architecture, or interfaces changed.
2. Refresh generated projections (`decapod rpc --op specs.refresh`) and record a fresh current-content review for each required spec (`decapod govern plan review-spec --path <spec-path> --disposition updated|unchanged-with-reason --reason "<findings>"`).
3. Stage changes, record `decapod govern artifacts checkpoint --id <id> --summary "..."`, commit, and rerun `decapod validate`.

### `SPEC_REVIEW_REQUIRED` / `SPEC_REVIEW_DISPOSITION_MISMATCH` / `SPEC_REVIEW_DECISION_REQUIRED` / `SPEC_MATERIALITY_CONTRADICTION`

- **`SPEC_REVIEW_REQUIRED`:** Record an explicit review for each required canonical spec with `decapod govern plan review-spec --path <spec-path> --disposition updated|unchanged-with-reason|requires-decision --reason "<findings>"`.
- **`SPEC_REVIEW_DISPOSITION_MISMATCH`:** `--disposition updated` was recorded for a spec with no authored prose delta (only generated attestation/fingerprint lines changed). Either make a substantive authored prose update or re-record the review with `--disposition unchanged-with-reason --reason "<substantive rationale>"`.
- **`SPEC_REVIEW_DECISION_REQUIRED`:** A spec review recorded `requires-decision`; obtain human judgment and record it with `decapod govern plan resolve-spec-review --path <spec-path> --decision-ref <ref> --reason "<accepted rationale>"`.
- **`SPEC_MATERIALITY_CONTRADICTION`:** Contract-bearing files (e.g., `.decapod/config.toml`, CI/deploy definitions, or public CLI/RPC/schema surfaces) changed while affected specs were marked `unchanged-with-reason` without a resolved human `decision_ref`. Update the affected living spec prose or obtain a human decision reference.

### `FINGERPRINT_ONLY_SPECS` / `REMOTE_FINGERPRINT_ONLY_SPECS` / `STALE_SPECS_MANIFEST`

- **`FINGERPRINT_ONLY_SPECS` / `REMOTE_FINGERPRINT_ONLY_SPECS`:** Only generated attestation/fingerprint blocks changed in `.decapod/managed/specs/*.md`. Author a material living-spec update (or record honest reviewed `unchanged-with-reason` attestations where applicable), refresh specs (`decapod rpc --op specs.refresh`), checkpoint, commit, and revalidate.
- **`STALE_SPECS_MANIFEST`:** `.decapod/managed/specs/manifest.json` does not match the current repository fingerprint. Run `decapod rpc --op specs.refresh` (or `decapod validate --refresh-specs`), update/review specs, checkpoint, commit, and revalidate.

### `PROOF_PROFILE_RECONCILIATION_REQUIRED` / `STALE_COMMAND_CONTRACT`

- **`PROOF_PROFILE_RECONCILIATION_REQUIRED`:** The candidate's source inventory changed relative to `proof.required_profile.reviewed_sources_digest` in `.decapod/config.toml`. Inspect the offending `changed_paths`, `declared_reviewed_sources_digest`, and `observed_sources_digest` printed by `decapod validate -v` (or `decapod rpc --op agent.init`), review the changed inventory files, update `reviewed_sources_digest`, checkpoint, commit, and revalidate.
- **`STALE_COMMAND_CONTRACT`:** `proof.repository_contract.reviewed_commands_digest` does not match the declared `proof.commands` / `executions` / `source_coverage`. Review the command declarations, update `reviewed_commands_digest` to `observed_commands_digest`, checkpoint, commit, and revalidate.

### `PLANE4_WITNESS_DB_CORRUPT` / `WITNESS_DB_PAGE0_ZEROED` / `WITNESS_DB_ALREADY_HEALTHY`

Plane 4 host-local `witnesses.db` (`<repo>.decapod/.local/witnesses.db`) operates in rollback-journal mode (`PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL`) with advisory `flock` (`witnesses.db.lock`) and zero SQLite WAL `-shm` mmap files (`#2885`).

- **`PLANE4_WITNESS_DB_CORRUPT` / `WITNESS_DB_PAGE0_ZEROED`:** `decapod system doctor check`, `decapod state status`, `decapod state witness inspect`, and `decapod data database {inspect,verify}` failed closed after detecting a zeroed page 0, invalid SQLite header, or failed `PRAGMA quick_check` without mutating disk. Run `decapod state witness recover --format json` (or `decapod data database recover --preserve-original-at <dir>`) to forensically quarantine the original corrupt bytes, any stale sidecars, and a SHA-256 `quarantine-receipt.json`, then reinitialize a clean `DELETE`-mode witness store. Never delete `.local/witnesses.db` manually (`INV-STORE-BOUNDARY`).
- **`WITNESS_DB_ALREADY_HEALTHY`:** `decapod state witness recover` refused to replace a healthy witness database. Pass `--force` only when intentionally rotating a verified healthy host witness store.

### `LOCAL_PREFLIGHT_GOVERNANCE_FAILED` / `LOCAL_PREFLIGHT_FMT_FAILED`

Fast local pre-push preflight checks (`#2848`) run before pushing candidate commits to remote source-CI workflows so deterministic governance and formatting failures surface locally in seconds instead of queueing remote CI. Local preflight is strictly fail-fast and never grants `publication_ready: true`.

- **`LOCAL_PREFLIGHT_GOVERNANCE_FAILED`:** `.decapod/governance.json` is missing required structural sections (`claims`, `sections.plan`, `sections.trajectory`), canonical `spec_reviews`, or checkpoints required by `assets/tools/source_ci/pre-build-validate.sh`. Record claims (`decapod govern artifacts claim --id <id> --statement "..." --falsifier "..." --status open --proof-ref <path>`), approve plan (`decapod govern plan approve`), bind spec reviews (`decapod govern plan review-spec ...`), checkpoint (`decapod govern artifacts checkpoint`), commit, and rerun `decapod validate`.
- **`LOCAL_PREFLIGHT_FMT_FAILED`:** `cargo fmt --all -- --check` failed for changed Rust sources in `accepted_base..HEAD`. Run `cargo fmt --all`, checkpoint (`decapod govern artifacts checkpoint`), commit, and rerun `decapod validate`.

### `LOCAL_VALIDATION_REQUIRED_BEFORE_PR` / `PUBLICATION_NOT_READY` / `PUBLICATION_WORKBRANCH_REQUIRED`

- **`LOCAL_VALIDATION_REQUIRED_BEFORE_PR`:** Decapod refuses to submit a GitHub PR while local validation fails (regardless of whether remote CI preflights are also configured). Fix the reported local validation failures, checkpoint, commit, confirm `decapod validate` passes green, and retry `decapod workspace publish`. Projects that explicitly wish to allow unvalidated/broken PR submissions may commit `skip_validation = true` in the accepted base `.decapod/config.toml`.
- **`PUBLICATION_NOT_READY`:** Complete exact-candidate readiness proof has not passed for the current committed `HEAD` and accepted base. Repair every reported blocker on the work branch, commit, and rerun `decapod validate`.
- **`PUBLICATION_WORKBRANCH_REQUIRED`:** Full validation and publication must run inside an isolated non-protected feature worktree created by `decapod workspace ensure`, never on `main`/`master`.

### `POLICY_SELF_AUTHORIZATION_REJECTED`

The candidate branch attempted to widen accepted repository policy in `.decapod/config.toml` (such as enabling `skip_validation = true`, `governance.main_merge = true`, `governance.standing_pr_merge = true`, or weakening security mediation) beyond the accepted base branch. Revert the policy widening on the candidate branch, or have a human maintainer review and merge the policy change on the accepted target branch first.

### `BROKER_UNKNOWN` / `NEEDS_PLAN_APPROVAL` / `CONTROLLER_CONTRACT_UNSUPPORTED` / `CANCELLED_UNCERTAIN_EFFECT` / `REMOTE_BRANCH_DIVERGED`

- **`BROKER_UNKNOWN`:** Acknowledgement was lost under datastore broker contention. Inspect state (`decapod todo list` / `decapod data broker verify`) or retrieve the original request ID; never blindly replay a non-idempotent mutation under a new request ID. Under heavy workstation contention, raise `DECAPOD_GROUP_BROKER_REQUEST_BUDGET_MS`.
- **`NEEDS_PLAN_APPROVAL`:** The governed plan in `.decapod/governance.json` is missing or still in `DRAFT`. Converge scope/intent and run `decapod govern plan approve` before validation or completion.
- **`CONTROLLER_CONTRACT_UNSUPPORTED`:** The configured remote source-CI carrier, protocol, or executor is unsupported by this Decapod binary. Do not repin config or run a manual build as a substitute; use an independently supported controller or preserve the blocker for human input.
- **`CANCELLED_UNCERTAIN_EFFECT`:** A supervised validation worker was interrupted by caller cancellation. Inspect workspace and datastore state before retrying `decapod validate`.
- **`REMOTE_BRANCH_DIVERGED`:** The remote branch tip is not an ancestor of local `HEAD`. Never force-push; fetch and reconcile divergence inside the isolated workspace (`decapod workspace reconcile`), revalidate, and retry publication.
