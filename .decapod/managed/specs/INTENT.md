## Remote Tag Drift Diagnostics (#2582), Audited Workstream Consolidation (#2830) & Remote-Wait Slot Release (#2948)

Removes three concrete operational friction points observed during governed multi-workstream delivery and shared-host validation while preserving every fail-closed custody, tag-integrity, and `INV-DAEMONLESS` invariant:

- **Actionable unfetched remote tag diagnostics & deduplicated text blocker summaries (`#2582`, `src/decapod/core/snapshot_provider/snapshot.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/lib.rs`)**: Keeps `verify_remote_tags` strictly fail-closed on any local-vs-remote tag divergence, classifies `remote_only`, `local_only`, and `mismatched` tag differences via `describe_remote_tag_drift`, and emits `REMOTE_TAGS_UNFETCHED` naming the unfetched tag(s) plus `git fetch origin --tags` whenever only unfetched remote tags differ. Deduplicates repeated identical `(code, detail)` blockers in text output (`format_blockers_text`) into a single count + sample-check summary while preserving complete per-obligation `blockers` objects in `--format json`.
- **Explicit audited multi-workstream consolidation in `reconcile-merge` (`#2830`, `src/decapod/core/governance_document.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Keeps default `decapod govern artifacts reconcile-merge` strictly fail-closed (`GOVERNANCE_MERGE_AUTHORITY_CONFLICT`) on distinct unaccepted workstreams while adding `--consolidate-workstreams --primary <change-id> --absorbed <change-id> --reason <reason>`, verifying non-empty rationale, exact `HEAD`/`MERGE_HEAD` identity match, matching `target_base`, and proven checkpoint chains on both parents via `inspect_checkpoint_history`, recording a typed `WorkstreamConsolidation` audit record in `.decapod/governance.json`, carrying forward non-conflicting claims/policy/obligations, invalidating stale `validation` receipts, and enforcing `#2909`'s Living Specs heading regression audit.
- **Release host-local compute slot before remote CI polling waits (`#2948`, `src/decapod/core/validate_slot.rs`, `src/decapod/lib.rs`, `src/decapod/validation_scope.rs`)**: Keeps `ValidateSlotGuard` held across all local builds/tests in `run_validate_command_local` and across local structural/`cargo fmt` preflight in `run_validate_command_remote`, then explicitly releases it via `validate_slot::release_before_remote_wait` strictly before `run_current_workbranch_readiness_with` so long remote GitHub Actions or Buildkite HTTPS polling waits never starve concurrent local `--wait-for-slot` validations or trigger false `host_under_ambient_load()` signals.

## Inline Remote-CI Lease Heartbeat (#2907), Merge Spec Heading Regression Detection (#2909) & Formal Factory Normalization Polish (#2898)

Hardens long-running remote validation custody, merge-time Living Specs integrity, and Ring-0 path/pattern normalization without adding background daemons or weakening fail-closed boundaries:

- **Inline poll-loop task lease heartbeat renewal during remote CI waits (`#2907`, `src/decapod/core/snapshot_provider/automatic.rs`, `src/decapod/core/validation_runtime/snapshot.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/todo_state.rs`, `src/decapod/lib.rs`)**: Prevents an active agent's default 1-hour exclusive task lease from expiring mid-wait during 60–80 minute GitHub Actions or Buildkite remote preflights while keeping `decapod validate` strictly daemonless (`INV-DAEMONLESS`, zero background threads or timers). Renews the active task's heartbeat inline inside the synchronous remote CI polling loop at a bounded interval strictly when the exact `(agent_id, task_id, lease_generation)` that entered validation still holds the lease, and aborts fail-closed immediately with `TASK_LIFECYCLE_CUSTODY_CHANGED` if another actor took over, superseded, or explicitly released custody.
- **Deterministic `SPEC_HEADING_REGRESSION` detection during `reconcile-merge` (`#2909`, `src/decapod/core/project_specs.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Compares top-level `

## ` headings in `.decapod/managed/specs/*.md` between the accepted base commit and current working tree (or target commit) during `decapod govern artifacts reconcile-merge` and Living Specs audits, failing closed with `SPEC_HEADING_REGRESSION` naming the exact spec file(s) and dropped heading(s) unless explicitly acknowledged via `--allow-dropped-spec-headings` while avoiding false positives on added/edited sections or headings inside fenced code blocks.
- **Round-4 Formal Factory normalization symmetry (`#2898`, `src/decapod/core/trajectory/execution.rs`, `src/decapod/core/validation_history.rs`)**: Rejects unsupported POSIX wildcard characters (`?`, `[`, `]`) in `normalize_governed_pattern` for symmetry with `normalize_governed_path`, and normalizes leading `./` segments in `ReleaseTransitionClaim.changed_paths` (and policy exemption paths) when comparing against `git diff --name-only`.

## Container/VirtioFS-Aware Bounded `observe_checkout()` Timeouts & Actionable Load Diagnostics (#2908)

Prevents clean containerized workspaces mounted over VirtioFS (with 50+ registered worktrees and concurrent containers) from falsely failing `decapod workspace attach` or `decapod validate` with generic `AUTHORING_CHECKOUT_UNVERIFIED` or `AUTHORING_CHECKOUT_CHANGED` when `git worktree list --porcelain -z` slightly exceeds 15 seconds, while preserving strict fail-closed checkout verification (`INV-BOUNDED-VALIDATE`):

- **Container/VirtioFS-aware bounded timeout policy (`#2908`, `src/decapod/core/workspace.rs`)**: Raises the `observe_checkout()` and `listed_worktrees()` bounded Git probe default from `15s` to `45s` inside containers (`DECAPOD_CONTAINER=1`, `/.dockerenv`, `/run/.containerenv`, `container` env) or under elevated ambient host load, while keeping `15s` on native hosts and allowing bounded override via `DECAPOD_OBSERVE_CHECKOUT_TIMEOUT_SECS` strictly clamped to `[15, 180]s` (treating `0`, negative, or non-numeric values as the bounded default so timeouts can never be disabled).
- **Distinct `TIMEOUT_UNDER_LOAD` + `decapod workspace prune-merged` recovery & strict fail-closed custody (`#2908`, `src/decapod/core/workspace.rs`, `src/decapod/core/authoring.rs`, `docs/agent/error-recovery.md`)**: Introduces typed `observe_checkout_checked()` / `CheckoutObservationTimeout` across authoring admission and TOCTOU re-verification so slow `git worktree list` timeouts fail closed with `AUTHORING_CHECKOUT_UNVERIFIED: TIMEOUT_UNDER_LOAD` plus an actionable `decapod workspace prune-merged` hint (never passing as verified and never falsely reporting `AUTHORING_CHECKOUT_CHANGED`), while genuine unregistered directories and real branch/checkout mutations continue failing closed with exact drift diagnostics.

## Workflow Rollout Activation (#2642, #2849) & Draft-Gated GitHub Release Controller Admission (#2879)

## Release completeness (#2642, #2849, #2879)

Keep the Docker recovery deadline at 25 minutes and retain the archive CLI parity probe on every release platform. A release tag can exist while platform builds are pending. The corresponding GitHub release stays in draft until the host job has staged all required archives and checksum files, uploaded assets and verified the returned count.

## Plane 4 Rollback-Journal Witness Integrity & `0.206.x to 0.207.x` Entrypoint Upgrade Continuity (#2885, #2883)

Eliminates cross-VM `virtiofs` SQLite WAL corruption on Plane 4 host witness storage (`#2885`) and ensures consumer repositories upgrading from `0.206.x` to `0.207.x+` auto-refresh generated entrypoints and pass `ENTRYPOINT_COMMIT_DISCIPLINE` without recreating branches (`#2883`):

- **Eliminate WAL/`-shm` corruption on Plane 4 `witnesses.db` with fail-closed diagnostics and governed forensic recovery (`#2885`, `src/decapod/core/witness_store.rs`, `src/decapod/plugins/doctor.rs`, `src/decapod/core/storage_inventory.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Switches `<repo>.decapod/.local/witnesses.db` from SQLite WAL (`-shm` mmap) to rollback-journal mode (`PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL; PRAGMA busy_timeout = 10000;`) coordinated by an advisory cross-process `flock` sidecar (`witnesses.db.lock`) and cleanly migrates legacy WAL-mode witness stores to `DELETE` mode with zero residual `-wal`/`-shm` files. Updates `decapod system doctor check`, `decapod state status`, and `decapod data database inspect` to verify the real SQLite header and `PRAGMA quick_check` fail-closed (never reporting `[PASS]`, `plane4_witness_count: 0`, or `missing_database` on a corrupt sidecar `witnesses.db`), and adds governed CLI forensic quarantine and recovery (`decapod state witness {inspect,recover}` and sidecar `decapod data database {verify,recover}`) that preserves original corrupt bytes and a SHA-256 `quarantine-receipt.json` before reinitializing (`INV-STORE-BOUNDARY`).
- **Recognize published `0.206.x` canonical entrypoint templates across upgrade auto-refresh and commit-history validation (`#2883`, `src/decapod/core/historical_entrypoints.rs`, `src/decapod/core/assets.rs`, `src/decapod/core/entrypoint_integrity.rs`, `src/decapod/core/entrypoint_integrity/history.rs`, `src/decapod/core/integration_removal.rs`)**: Registers the exact published `v0.200.0..=v0.206.2` canonical entrypoint template bodies (`AGENTS.md`, `CLAUDE.md`, `CODEX.md`, `GEMINI.md`) so `classify_entrypoint_alignment` reports `StalePin`, `refresh_entrypoint_metadata` auto-refreshes `0.206.x -> 0.207.x+` (preserving user-authored blocks), and `ENTRYPOINT_COMMIT_DISCIPLINE` (`validate_committed_history`) accepts earlier historical commits on consumer branches carrying exact release-bound `0.206.x` templates while still failing closed on tampered bodies, forged fingerprints, and un-refreshed candidate `HEAD`s.

## Formal Factory Verification, Stagnation Stability, Scope Freeze, Verifier Independence & Sidecar Verification History (#2661, #2589, #2588, #2578, #2868)

Tightens Decapod's Ring-0 verification and transition kernel so intent alignment, stagnation detection, governed execution scope, independent verification claims, and post-commit verification receipts remain fail-closed, deterministic, offline-capable, and free of any new daemon, scheduler, second ledger, or mandatory model judge:

- **Assessment-backed trajectory `intent_alignment` (`#2661`, `src/decapod/core/trajectory.rs`, `src/decapod/core/governance_document.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`, `tests/unit/core/trajectory_tests.rs`)**: Stops fresh trajectories from claiming `TrajectoryVerdict::Supported` merely because `original_intent` and `derived_intent` are both nonempty. With no assessment, verbatim copies, paraphrases, and contradictions all stay `TrajectoryVerdict::Unassessed` across init, reread, and replay, and `write_trajectory` / `append_instruction` / `merge_trajectory_section` upgrade legacy `1.0.0`/`1.1.0` trajectories to `1.2.0` on write, mutation, or intent merge while read-only historical `1.0.0`/`1.1.0` hashes still verify without rewriting past verdicts in place. Support requires non-empty `required_obligations` covered by revision-bound independent (`AlignmentEvidenceKind::Independent`) criteria matching the current accepted source revision and interpretation digest, rejects `AlignmentEvidenceKind::MakerSelfTest` and `AlignmentEvidenceKind::TextSimilarityOrSummary`, requires qualified evidence for `IntentCriterionOutcome::Contradicted` before overriding a qualified `Preserved` criterion, preserves a counterfactual boundary when no schema/policy defines an unstated obligation, and exercises required outcome checks (CSV invoice export criteria and documentation-workaround logging).
- **Presentation-invariant stagnation fingerprints & deterministic transition recovery (`#2589`, `src/decapod/core/obligation_ledger.rs`, `src/decapod/core/governed_transition.rs`, `src/decapod/core/sidecar_state.rs`, `tests/obligation_ledger_tests.rs`)**: Separates material obligation identity, prerequisites, and applicable evidence from display-only recovery hints so hint wording changes cannot reset stagnation rounds, while genuine prerequisite/evidence changes reset progress. Adds the deterministic 5-check transition decision table (`decide_governed_transition`, advancing only when `needs == scope == grant == record == Yes`, `verdict == Pass`, and canonical identity/`event_id`/`destination` are non-empty), finite-deadline `PendingAttempt` race/expiry semantics with readback-evidence-gated retry, digest-checked completion protection against malformed noise and conflicting hashes, malformed pre-deadline rejection without false expiry, and collision-free SQLite/sidecar transition trace recording (`record_transition_durable` returning exact persisted `event_id`, `read_transition_traces`) with monotonic `seq` ordering and `ReconciliationPending` on write failure.
- **Effect-boundary scope freeze (`accepted_work × live_grant` 2×2 matrix) (`#2588`, `src/decapod/core/trajectory/execution.rs`, `tests/unit/core/execution_checkpoint_tests.rs`)**: Enforces the full 2×2 separation between accepted work scope and live delegation grant at the governed effect boundary after `verify_execution_resume`, binding and cross-checking the returned `ExecutionCheckpoint` (including live claimed task custody for `request.actor`), normalizing concrete `target_paths` (rejecting traversal `..`, `//` bypasses, and glob metacharacters `*`/`?`/`[`/`]`) and `*`/`**`/root `"."` patterns (`O(n * m)` DP with collapsed consecutive `**`) consistently across `AcceptedConstraint`, `LiveDelegationGrant`, `adopt_scope_edit`, `plan.constraints.forbidden_paths`, and `trajectory.repo_scope`, rejecting empty `target_paths`, validating grant holder/non-self-minting/revisions, failing closed on `ProofJudgment::Failed`, gating owner-only scope edits (rejecting empty `constraints`, blank `added_actions`, and empty no-op edits while supporting glob `added_paths`/`removed_forbidden_paths`) through `adopt_scope_edit`, checking pre-dispatch append failures and post-dispatch lost acknowledgements, and keeping unrelated parallel work eligible.
- **Claim-level verifier independence qualification (`#2578`, `src/decapod/core/governed_transition.rs`)**: Closes the canonicalized reused-evidence-across-axes bypass in `judge_verifier_integrity` and introduces `FrozenIndependencePolicy`, six-role attribution (`ClaimAttributionSet`), state-freshness-ordered mandatory blinded `Proven` verdict verification (`RecordedIndependentVerdict`, returning `Stale` on stale failures rather than overriding repaired states while preserving current-state `Failed` verdicts even when `policy.require_independent_verification == false`), union enforcement of policy and caller isolation axes, fail-closed blank `envelope.verifier_identity` and trimmed non-empty actor/revision/delegation checks (`delegation.human_principal` distinct from maker, evaluator, and reviewer; `requires_routine_human_approval`), and selective invalidation (`affected_evidence_on_input_change`).
- **Sidecar verification history lookups with byte-identical `.decapod/governance.json` (`#2868`, `src/decapod/core/validation_history.rs`)**: Wires `lookup_for_target`, `lookup_current_workunit`, and explicit-reference `current_workunit_proof` (`lookup_current_workunit_record`) onto `refs/decapod/governance/verification` in sidecar mode with deterministic ordering, `Revoked` > `Superseded` > `TARGET_SCOPED_PROOF_REJECTED` priority, `requirement_binding` checks, fail-closed `Unavailable` reporting for invalid SHAs, tampered digests, unavailable sidecars, and unsupported cloud backends, and Git-verified release exemptions (`evaluate_target_verification_status`) that verify actual commit ancestry and exact normalized `claim.changed_paths == git diff --name-only base..sha` equality rather than trusting self-claimed paths or superficially identical labels.
- **Implementation vs. follow-up wiring boundary**: Live kernel paths (`trajectory::{init_trajectory, record_trajectory, write_trajectory, append_instruction}`, `obligation_ledger::{derive_obligation_ledger, StagnationTracker}`, `governed_transition::{judge_verifier_integrity, record_transition}`, and `validation_history::{lookup_for_target, lookup_current_workunit, current_workunit_proof}`) are wired in-place; the newly added Ring-0 kernel evaluators (`evaluate_effect_boundary`, `decide_governed_transition`, `PendingAttempt`, `qualify_claim_independence`, `evaluate_target_verification_status`) are implemented and verified as standalone Ring-0 primitives, with higher-level interactive CLI/harness orchestration wiring tracked as follow-up work.

## Agent-Initiated Authenticated Checkout & Durable Recovery

Extends Decapod's existing authenticated Marketplace and cloud handoff (`MarketplaceClient` and `cloud_admin::validate_checkout_continuation_url`) — without introducing a second payment client — to support buyer-approved checkout and fresh-process provider-backed verification across **Pro**, **paid plugins**, and **approved service quotes**:

- **Authoritative principal-bound offers & explicit human confirmation (`src/decapod/core/marketplace.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Requests authoritative server-issued offers (`CheckoutOffer`) disclosing item, scope, repository seat quantities where relevant, currency, amount, recurrence, applicable discounts, and tax determination. Explicit human confirmation (`HumanConfirmationDecision::Confirmed`) is mandatory before initiating checkout; declining or remaining silent produces zero checkout and zero purchase, and account changes or price/terms drift after quoting fail closed (`CHECKOUT_REQUOTE_REQUIRED:*`) to force re-quoting and fresh confirmation.
- **Durable opaque operation custody, verified HTTPS handoff & service qualification gate (`src/decapod/core/marketplace.rs`, `src/decapod/core/cloud_admin.rs`)**: Persists ONLY opaque operation references and non-secret metadata outside the source repository and `.decapod` sidecar (`$DECAPOD_MARKETPLACE_HOME/checkout-operations/<op_ref>.json`, `0600`), never storing payment card details, bearer tokens, or hosted Checkout bearer URLs in disk state, telemetry, model context, or Git. Validates continuation URLs via `cloud_admin::validate_checkout_continuation_url` (accepting verified HTTPS provider URLs including Stripe `/g/pay/...` and `/c/pay/...` and authenticated site URLs without hardcoding a single prefix, while rejecting `http://`, loopback, placeholders, userinfo, fragments, and credential query parameters), supports headless short-lived browser handoff, keeps unapproved service requests in qualification, and rejects device-token-issued quote approvals (`CHECKOUT_DEVICE_TOKEN_CANNOT_APPROVE_QUOTE`).
- **Fresh-process provider-backed verification & idempotent anti-double-billing (`src/decapod/core/marketplace.rs`, `tests/marketplace_agent_checkout.rs`)**: Resumes in a fresh process from the opaque `operation_ref` against authenticated provider-backed status (`verify_checkout_operation`), refusing to claim completion on browser redirect alone, verifying paid Pro seat allocations, restorable paid plugins without project auto-activation (`CHECKOUT_PLUGIN_AUTO_ACTIVATION_FORBIDDEN`), or exact paid service engagements/invoices, and preserving a single order across duplicate prompts, cancellations, and offline retries via deterministic idempotency keys.

## Reproducible host evidence (#2862)

Researchers following the v0.199 Omnigent report need the versioned fixture,
oracle and receipts from a clean clone. Keep the recorded outcomes, label
unavailable identities, and separate what anyone can replay from telemetry
that an operator can only check against retained private files.

## Deterministic Scoped Containment & Evidence-Bound Recovery (#2880)

Strengthens Decapod's local governance kernel so authorized owners can constrain, suspend, release, or retire governed work across interchangeable agents without conflating authority with process liveness or transport delivery (`#2880`):

- **Scoped containment & evidence-bound recovery (`#2880`, `src/decapod/core/action_admission.rs`, `src/decapod/core/action_admission/scoped_containment.rs`, `tests/scoped_containment_2880.rs`)**: Extends the existing pre-action admission, custody, lease, and receipt contracts (zero second scheduler, ledger, daemon, or plugin) with governed dispositions (`active`, `scoped_hold`, `scoped_restriction`, `revocation`, `authorized_release`, `retirement`), strict 5-layer separation (authority disposition, observed worker lifecycle, transport delivery, admitted effects, and completion/evidence state), lost-reply and replacement-worker reconciliation (rejecting stale acknowledgments, reconciling single confirmed effects without replay, permitting retries only after confirmed absence over complete independent observations, and opening scoped investigations on duplicate/conflicting effects even when final bytes match), helper-revision fan-out correlation preserving first proposals and limiting intervention strictly to proven dependencies (`#2737`), and cold independent recipient recovery without originating chat history.

- **Non-authoritative peer handoffs, concurrent gap reconciliation, composed verification, required-result completeness, and cold-session durability (`src/decapod/core/peer_collaboration.rs`, `#2681`, `#2895`)**: Persists bounded `ScopedPeerRequest` proposals (`peer.request.propose` / `peer.request.withdraw`), concurrent `PeerGapProposal` reconciliations (`peer.gap.propose`), exact `(composed_head_sha, composed_tree_sha)` composed integration verdicts (`evaluate_composed_integration`), and epistemic impossibility/blocked records (`peer.obligation.impossibility_claim` / `peer.obligation.blocked`), ensuring proposals or knowledge notes never create custody, rewrite intent, widen scope, grant authority, or satisfy checks, green local checks alone never discharge broken or behavior-omitting composed integration, accepted intent with explicit `required_results` denies discharge whenever any required independent result is missing, duplicated, optional-only, superseded, stale, or unresolved in conflict (while preserving behavior-only compatibility, order-invariant verdicts, authorized replacements, and explicit authorized intent amendments), unsubstantiated impossibility claims downgrade to non-discharging hypotheses, and substantiated explicit `blocked` dispositions remain unresolved across cold session replacement.

## Sidecar Target/Workunit Verification Lookups (#2868) & Embedded `decapod memoria` Sidecar Alignment (#2843)

Completes sidecar verification lookup parity across secondary commit-addressed history helpers (`#2868`) and aligns the first-class embedded `decapod memoria` CLI with active `[state].backend = "sidecar"` repositories (`#2843`), keeping zero legacy `.decapod/data/decapod.db` SQLite files created and preserving strict authority separation between Plane 2 `ControlPlane` verification receipts and `AdvisoryMemory` project knowledge:

- **Target-scoped & workunit-indexed sidecar verification lookups (`#2868`, `src/decapod/core/validation_history.rs`, `tests/unit/core/validation_history_sidecar_tests.rs`)**: Routes `validation_history::lookup_for_target` and `validation_history::lookup_current_workunit` (alongside `current_workunit_proof` reference checks) through Plane 2 `refs/decapod/governance/verification` when `history_uses_sidecar()` is true, preserving deterministic `(recorded_at_secs, event_id)` total ordering, revocation/supersession disposition filtering (`check_sidecar_disposition`), retained historical evidence inspection via `lookup`/`lookup_record`, and fail-closed `VALIDATION_HISTORY_BACKEND_UNSUPPORTED` rejection for unsupported hosted cloud backends.
- **Sidecar-aligned `decapod memoria` CLI (`#2843`, `src/decapod/core/memoria_cli.rs`, `src/decapod/core/sidecar_state.rs`, `tests/memoria_cli_integration.rs`)**: Routes `decapod memoria {init|status|remember|recall|search}` onto the active `<parent>/<repo>.decapod` branchless sidecar knowledge plane (`refs/decapod/writers/*`, `DatagramPlane::AdvisoryMemory`) whenever `state_runtime::effective_state_backend_for_project` resolves `StateBackendKind::Sidecar` (reporting `mode: "sidecar_memoria"`, `authoritative_writer: "SidecarMemoria"`, and `stage: "SidecarAuthoritative"` instead of `LegacySqliteAuthoritative`), keeps personal `--store` stores strictly isolated from project discovery, excludes revoked/superseded/pending entries from accepted recall/search answers, and distinguishes `missing_sidecar`, `empty`, `pending`, `inaccessible`, `stale`, and `populated` states with zero SQLite creation.

## Load-Aware Preflight & VirtioFS Git Timeouts (#2901), Canonical-Local Root Isolation (#2682), HTTP Parity Timeout Hardening (#2642) & Verifier Recovery Guidance (#2882, #2871)

Hardens local validation ergonomics under concurrent multi-agent load, resolves the `canonical_local_target = true` + `INV-ROOT-ISOLATION` deadlock when fetched `origin/<target>` is strictly ahead of an untouched local target branch, removes spurious 15s HTTP-parity timeout flakes under ambient load, and clarifies two-step monotonic fixture-pin PRs versus genuine `#2818` Layer B contract transitions in embedded agent docs:

- **Slot-serialized, deduplicated, load-aware bounded `cargo fmt` & VirtioFS `git cat-file` timeouts (`#2901`, `src/decapod/core/validation_runtime/local_preflight.rs`, `src/decapod/core/validate_slot.rs`, `src/decapod/core/entrypoint_integrity/history.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/lib.rs`)**: Acquires the configured local validation slot before local `cargo fmt` preflight (with process-local reentrancy tracking to prevent self-deadlock), deduplicates redundant `cargo fmt --all -- --check` executions on the exact same clean committed tree within one process, raises defaults to load/container-aware bounded budgets configurable via `DECAPOD_LOCAL_PREFLIGHT_FMT_TIMEOUT_SECS` (`[5, 300]s`) and `DECAPOD_GIT_CAT_FILE_TIMEOUT_SECS` (`[15, 300]s`) without allowing `0`/unbounded timeouts (`INV-BOUNDED-VALIDATE`), and emits distinct fail-closed `LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD` and `TIMEOUT_UNDER_LOAD` diagnostics separate from actual formatting drift or entrypoint tampering.
- **Read-only strictly-behind `canonical_local_target` resolution preserving `INV-ROOT-ISOLATION` (`#2682`, `src/decapod/core/workspace.rs`, `src/decapod/core/validation_runtime/repository_host.rs`, `src/decapod/core/validation_history.rs`)**: Resolves `refs/remotes/origin/<target>` read-only across canonical repository authority, pre-merge `RepositoryHost::accepted_target()`, workunit proof currency, and post-merge `todo done --validated --commit` integration checks whenever local `refs/heads/<target>` is a strict ancestor of fetched `origin/<target>` (zero mutation to root checkout or local refs), while keeping diverged and local-ahead target branches strictly fail-closed with explicit `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT` diagnosis.
- **Healthy HTTP-parity timeout hardening (`#2642`, `tests/observability_projections.rs`) & embedded agent error-recovery guidance (`#2882`, `#2871`, `docs/agent/error-recovery.md`)**: Raises the outer healthy compiled-binary HTTP-vs-stdio parity timeout to 60s (with matching 65s client socket timeout) while keeping bounded-child-timeout negative controls strict and fast; adds crisp embedded recovery guidance distinguishing 2-step monotonic fixture-pin PRs (and `#2871` Go whole-package overlay boundaries) from genuine `#2818` Layer B transitions referencing `#2882`'s zero-CLI `--github-issue <N>` and Darkmatter Touch ID (WebAuthn) approval channels.

## Exact Scoped Handoff Task/Obligation Resolution, Bounded Pagination, 4-Way Coverage & Order-Independent Intent Binding (#2881)

Fixes local and cross-backend `inquisition.handoff` omissions where unrelated completed or active task prefixes past row 64 caused the selected active task's custody row to vanish, unrelated met or open obligations past row 128 pushed the selected open obligation out of the causal graph and handoff bundle, map enumeration order could attach a task or obligation to the wrong intent, and unreadable `.decapod/data` directories were silently masked as complete empty observations:

- **Exact authorized task lookup & coherent single-observation binding (`src/decapod/core/observability_projections/snapshot.rs`, `src/decapod/core/inquisition/handoff.rs`, `src/decapod/core/dactyl_todo.rs`, `src/decapod/core/sidecar_state.rs`)**: Resolves a requested `task_id` by exact repository/worktree and ID (`WHERE id = ?1 LIMIT 1` locally; direct `get_task_readonly` on remote `DactylRemoteTaskReadAdapter` without a 1024-row scan; offline read-only frontier lookup on local Memoria sidecars) while leaving `read_tasks_readonly` discovery lists unchanged for other callers. Binds custody, current plan membership, adopted intent (`task.intent_anchor`), and permissible shared requirements (`obligation_edges`) in one coherent bounded observation without first-map-key or sole-map-key fallback (`TASK_NOT_FOUND`, `TASK_OUTSIDE_CURRENT_PLAN`, `MISSING_INTENT_BINDING`, `AMBIGUOUS_INTENT_BINDING`).
- **Indexed scoped obligation selection, bounded pagination & mutation-aware continuation (`src/decapod/core/inquisition/handoff.rs`, `src/decapod/core/causal_graph.rs`)**: Selects applicable obligations in SQL before clipping presentation via `obligation_intent_ref_v1` keyset paging (`WHERE intent_ref = ?1 AND status NOT IN ('met', 'closed') AND id > ?2 ORDER BY id ASC LIMIT page_size + 1`) plus bounded shared-dependency traversal over `obligation_edges` (defeating live-decoy status-only prefix loss with zero unbounded `COUNT(*)` scans and zero read-side DDL/writes). Exposes `max_obligations_per_page` (`1..=128`) and MAC-authenticated opaque `continuation_cursor` (`hc1.<hex>`) across CLI (`decapod inquisition handoff`), RPC (`inquisition.handoff`), and MCP (`decapod_inquisition_handoff`), rejecting tampered, scope-mismatched, or stale post-mutation cursors (`INVALID_CONTINUATION_CURSOR`, `CONTINUATION_SCOPE_MISMATCH`, `STALE_CONTINUATION_CURSOR`) while allowing fresh scoped recovery.
- **Explicit 4-way coverage honesty & order-independent intent binding (`src/decapod/core/inquisition/handoff.rs`, `src/decapod/core/inquisition/mod.rs`, `src/decapod/core/causal_graph.rs`, `src/decapod/core/state_runtime.rs`)**: Distinguishes `complete`, `partial`, `unavailable`, and `denied` consistently across `PortableContextBundleV2.coverage` and `InquisitionReceipt.coverage` (`BoundedCoverage` with `TypedObservationDiagnostic`), prevents `EACCES` on `.decapod/data` from being masked as `Ok(None) -> Complete` or silently misclassified as Sidecar, preserves strict backend isolation on project-sidecar and remote/cloud routes with zero local SQLite substitution, keeps `grants_current_readiness == false` unconditionally, and ensures neither `causal_graph.rs` nor `handoff.rs` attaches validated task/obligation edges to a primary intent by map or JSON insertion order.

## Built-In Offline Constitution Packaging, CLI/RPC Parity & Handwritten `OVERRIDE.md` Custody (#2803, #2767, #2832)

Keeps the complete 241-node `assets/constitution.json` graph built into the default, free, offline Decapod binary while keeping optional Tier 1 plugin extraction separate, eliminates override-only read divergence between CLI and RPC, prevents extension-only Memoria stores from shadowing the built-in Constitution, and protects handwritten `.decapod/OVERRIDE.md` files from silent replacement or false-success checksum caching:

- **Default offline Constitution packaging & build-time admission (`Cargo.toml`, `assets/build/compress_constitution.rs`, `src/decapod/core/extracted_plugins.rs`, `#2803`, `#2767`)**: Includes `assets/constitution.json` in Cargo package metadata, validates and embeds the full 241-node graph via `constitution_admission::validate` alongside `core/KERNEL_ORIENTATION` and `docs/agent/*`, sets `BUNDLED_CONSTITUTION_INCLUDED = true` and `BUNDLED_CONSTITUTION_NODE_COUNT = base_count`, and delegates `extracted_plugins::is_bundled_constitution_enabled()` to `core::assets::is_bundled_constitution_enabled()` as the single source of truth.
- **CLI/RPC parity & non-shadowing base resolution (`src/decapod/core/constitution_cli.rs`, `src/decapod/core/constitution_provider.rs`, `src/decapod/core/assets.rs`, `#2767`)**: Requires a resolved base document in both `decapod constitution get <id> --resolved` and `constitution.get` RPC (never returning override-only output when the mandatory base is missing), and allows extension-only Memoria Constitution stores to fall through to the built-in Constitution rather than shadowing base nodes.
- **Lossless handwritten `OVERRIDE.md` preservation & fail-closed directive validation (`src/decapod/core/assets.rs`, `src/decapod/core/docs_cli.rs`, `src/decapod/lib.rs`, `#2832`)**: Preserves markerless/handwritten `.decapod/OVERRIDE.md` bytes verbatim across `init`, re-init, `blend_overrides`, and `render_fenced_override_upgrade`, reports unparsed markerless text distinctly as `OverrideChecksumStatus::UnmarkedInactive` with a safe non-mutating migration hint, and runs `assets::validate_override_structure` before refreshing or confirming any cached checksum (even with `--force` or on a cache hit) so duplicate IDs, unknown directive IDs, and unclosed body fences fail closed without clobbering last-valid evidence.

## Unified Multi-Workstream Consolidation & Ring-0 Preservation (#2479, #2482, #2484, #2494, #2572, #2596, #2652, #2658, #2668, #2725, #2737, #2740, #2764, #2765, #2766, #2767, #2768, #2781, #2782, #2783, #2785, #2795, #2801, #2802, #2803, #2807, #2808, #2811, #2814, #2816, #2822, #2824, #2828, #2831, #2833, #2835, #2836, #2845, #2846, #2848, #2849, #2851, #2856, #2857)

Unifies the open non-release engineering, custody, slim-kernel, marketplace-host, developer-experience, public-documentation, and OpenResearch workstreams onto `origin/master` while preserving every original commit lineage and keeping zero private references in public artifacts:

- **Slim-kernel compatibility with Ring-0 governed decision lineage and advisory budgeting (`src/decapod/core/decide_compat/governed_lineage.rs`, `src/decapod/core/docs.rs`, `src/decapod/core/watcher.rs`)**: Retains `#2766`/`#2803`'s extraction of interactive `plugins/decide.rs` and `plugins/knowledge_outcome.rs` and removal of `tiktoken-rs`, while preserving Ring-0 `core::watcher` (`decapod govern watcher run`), Ring-0 `#2494` A→B→A 30→7→30 governed decision lineage and reversal in `core::decide_compat::governed_lineage`, read-only `#2737` advice lineage inside `core::observability_projections::source_provenance::knowledge_trace`, and zero-dependency deterministic advisory token budgeting (`estimate_advisory_tokens`, `encoding: "decapod-lex-v1"`) for `#2572`.
- **Fail-closed completion replay and archived/migrated prerequisite verification (`src/decapod/core/sidecar_state.rs`, `tests/archived_task_exact_lookup_2811.rs`, `tests/ecdysis_v1_sidecar_empirical_eval.rs`)**: Compares the complete proposed receipt after revision validation before incrementing `proof_revision` so lost-acknowledgement replays remain idempotent, clears `migrated_no_proof` when verified commit-bound proof repairs a migrated receipt, and rejects archived, claimed-only, and migrated no-proof prerequisites on both closure paths without trusting bare `frontier.completed_ids`.
- **SDK conformance vs. signed release admission separation & OpenResearch packaging (`#2764`, `#2836`, `#2856`, `#2857`, `docs/research/verify_research_packages.py`)**: Keeps local `artifact.sha256_format` validation separate from signed `artifact.sha256_integrity` admission and ships verified public OpenResearch bundles with `Authority_Is_Not_Intelligence.pdf` preserved verbatim.

## Reversible Opt-In `context.resolve` Display Projections (#2822)

Reduces repeated serialized context inside a single `context.resolve` / `context.scope` reply while preserving every field, source identity, citation, revision, scope, disposition, receipt, mandate, and allowed next operation, and keeping the default CLI, JSON, RPC, and MCP contracts 100% unchanged:

- **Zero silent default changes (`src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**: Default `context.resolve` responses remain identical pretty-printed JSON. Existing `tier: "minimal"` (#2274) and recovery wording comparisons (#2788) remain separate contracts, and the free offline local path (#2766) works with zero new dependencies, services, plugins, or model calls.
- **Explicit opt-in whitespace compaction and reversible same-reply deduplication (`src/decapod/core/context_display.rs`)**: Adds `ContextDisplayMode` (`default` | `compact_json` | `one_copy_display`) on `ContextResolveParams`. `compact_json` removes RFC 8259 insignificant whitespace outside strings while preserving exact field order, number spellings, and string bytes. `one_copy_display` shares only genuinely identical non-null allowlisted values (`>= 160` bytes) within the same reply inside a strictly non-authoritative `display_only: true` wrapper while preserving direct readability of mandates, receipts, security orientation, governed plans, blockers, and `allowed_next_ops`, verifying exact round-trip recovery, and falling back safely on errors, minimal tier, unsupported schemas, malformed/ambiguous input, or payload growth.
- **Cold independent recovery and negative controls (`tests/context_resolve_display_2822.rs`)**: Verifies changed citations, differing revisions with identical text, changed permissions/visibility, stale fragments, denied content, absent/null/empty distinctions, escaped and multilingual strings, significant whitespace and exact number spellings, reordered arrays and multiplicity, unknown fields, malformed/unauthorized/duplicate references, inert caller `$ref` text, non-authoritative `display_only` rejection, anti-growth fallback, and cold independent reader recovery with original receipt verification (coordinating handoff testing with #2572).

## Governed Merged-Worktree Pruning (`#2845`) & Daemonless `flock` Host Validation Slot Coordination (`#2846`)

Improves host-local multi-agent ergonomics and disk hygiene without weakening any Decapod custody, isolation, or proof invariant:

- **Governed `decapod workspace prune-merged` & actionable `WORKSPACE_DISK_SPACE_LOW` hints (`#2845`, `src/decapod/core/workspace_prune_merged.rs`, `src/decapod/core/workspace_capacity.rs`, `src/decapod/core/todo.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Introduces `decapod workspace prune-merged [--dry-run] [--format text|json]` to inspect and safely reclaim clean, merged, unleased Decapod-managed local worktrees under `.decapod/workspaces/` (never touching the root checkout, current `cwd` worktree, dirty worktrees, unmerged branches, externally owned worktrees, or active unexpired todo leases). Enhances `WORKSPACE_DISK_SPACE_LOW` diagnostics to report the count and estimated reclaimable bytes of eligible clean merged local worktrees and recommend `decapod workspace prune-merged --dry-run`.
- **Daemonless OS-kernel `flock` validation slot coordination (`#2846`, `src/decapod/core/validate_slot.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Adds opt-in `--wait-for-slot` and `--max-local-slots <N>` (also enabled via `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS`) on `decapod validate` backed by per-user OS kernel `flock` lockfiles (`$TMPDIR/decapod-validate-slots/slot-<idx>.lock`, overridable via `DECAPOD_VALIDATE_SLOT_DIR`). Preserves `INV-DAEMONLESS` (zero background daemons; automatic kernel release on `SIGKILL`) and `INV-BOUNDED-VALIDATE` (bounded wait timeout), while emitting concise non-blocking `stderr` notices when concurrent local validations are detected without interfering with JSON `stdout` or weakening any proof budget.

## Cold Exact Archived-Task Resolution, Bounded Closure Accounting, Exact Advice Lineage & A→B→A Decision Reversal (#2811, #2652, #2725, #2737, #2494)

Ensures that long-lived Decapod repositories keep hot active-frontier work fast and bounded while preserving exact historical resolution for archived tasks, exact reverse lineage from advice to the work that applied it, and authority-enforced A→B→A decision reversal without introducing parallel stores, weakening privacy/restricted boundaries, or conflating bulk-seeded history with real closures:

- **Exact archived-task identity resolution beyond the recent history window (`#2811`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_backend.rs`, `tests/archived_task_exact_lookup_2811.rs`)**: Guarantees that a completed or archived task remains resolvable by exact task ID past `10,000+` newer receipts (`decapod todo get --id <id>` and `SidecarStateRepo::resolve_archived_task_exact`) via a sharded content-addressed cold index (`note-data/index/tasks/`), bounded fallback scan, `MMBA0002` archive compaction, and rebuild recovery (`rebuild_task_archive_index`), while keeping hot active frontier listing constant-cost, distinguishing authoritative misses from incomplete history and restricted/unauthorized lookups (zero existence disclosure), preserving historical decision bindings (`TaskDecisionBinding`), and maintaining parity across bare clones, process restarts, and cross-repository isolation.
- **Separation of seeded Glacier archives from actual task closures & bounded active frontier serialization (`#2652`, `#2725`, `src/decapod/core/sidecar_state.rs`)**: Distinguishes bulk-seeded archive fixtures (`seeded_archive_count`) and migrated no-proof records (`migrated_terminal_count`) from real task closures (`actual_closed_task_count`), bounds serialized `ActiveFrontierState.completed_ids` and `archived_ids` strictly to IDs actively referenced by open tasks' `depends_on` edges (`O(|active| + |active_deps|)` bytes across `10,000+` real closures), and recovers previously unreferenced closed or archived prerequisites on demand from the cold archive index while preserving cold identity collision checks across `add_task` and `add_tasks_batch`.
- **Exact advice lineage, presentation separation & support-loss review (`#2737`, `#2788`, `#2765`, `src/decapod/core/observability_projections/source_provenance/knowledge_trace.rs`, `src/decapod/plugins/memoria_bridge.rs`, `tests/knowledge_trace_2737.rs`)**: Adds read-only, non-initializing `decapod data knowledge trace` (`decapod.knowledge-trace.v1`) across legacy SQLite, project `.decapod/memoria/`, and local `<repo>.decapod` sidecar stores (with zero legacy `decapod.db` creation and zero silent cross-store fallback) to return the exact advice revision behind a decision and the historical work that actually applied it (`record_item_application`), separating presentation identity (`ItemStageObservation.presentation_id`, `#2788`), exposing support-loss lifecycle states (`active|superseded|archived|suppressed`), visible local correction paths, two-hop derivations, and withheld-intermediate detection (`RepoMemoriaStore::trace_source`), plus an explicit compiled review analyzer (`analyze_trace_for_review`, `decapod.knowledge-trace-review.v1`, `#2765`).
- **Owner-reserved A→B→A decision reversal & adversarial governance controls (`#2494`, `src/decapod/core/decide_compat.rs`, `src/decapod/core/decide_compat/governed_lineage.rs`, `src/decapod/core/observability_projections/source_provenance.rs`, `tests/decision_version_trace_2494.rs`)**: Extends the existing `core::decide_compat` / `source_provenance.rs` store (no second decision store, while keeping interactive `plugins/decide.rs` extracted) so owner-reserved policy changes can move `D1 -> D2 -> D3` (e.g., 30 -> 7 -> 30 days) with distinct adoption identity, exact predecessor binding, reason, proposer, authorizing principal, authority basis, effective/recording timestamps, and permitted evidence refs; keeps drafts, rejections, self-acceptances, edited proposals carrying stale consent, reasonless changes, and replayed `D1` IDs strictly unable to govern or appoint successors; answers fresh-reader queries separately for (a) what governs now (never emitting a former rule as current, honoring future effective dates and retirements without replacement) vs (b) why an earlier choice was made; enforces CAS-like expected-predecessor checks, idempotent duplicate delivery, and order-independent preservation of unresolved competing branches; and preserves permitted rationale chains without recreating removed archived payloads across snapshot restore, stale offline writer replay, and fresh-client rebuilds.

## Ecdysis Empirical Migration Checkpoint Consolidation Alignment (#2833)

Aligns the `v1/ecdysis` empirical migration evaluation suite (`tests/ecdysis_v1_sidecar_empirical_eval.rs`, `eval_07` and `eval_07b`) with `#2773`'s witness-store consolidation so crash-resume and non-destructive rollback verification directly proves consolidated `<project>.decapod/.local/witnesses.db` (`host_kv_meta`) checkpoint and receipt custody, confirms zero legacy `.decapod/data/migration_checkpoint.json` / `migration_receipt.json` files are emitted, and enforces fail-closed `MIGRATION_IN_PROGRESS` write fencing across simulated mid-migration crashes, idempotent resume, and rollback.

## Fast Local Pre-Push Structural & `rustfmt` Preflight (#2848) & Release Archive CLI Subcommand-Surface Parity Gate (#2849)

Eliminates wasted remote multi-platform CI cycles on deterministic structural/formatting drift (`#2848`) and closes the release-archive vs CI binary CLI surface divergence gap (`#2849`) without weakening remote CI authority or bypassing Decapod's two-step workflow-digest governance:

- **Fail-fast local pre-push preflight before remote source-CI (`#2848`, `src/decapod/core/validation_runtime/local_preflight.rs`, `src/decapod/core/validation_runtime/snapshot.rs`, `src/decapod/core/workspace.rs`, `src/decapod/lib.rs`, `docs/agent/error-recovery.md`)**: Before `decapod validate` pushes candidate commits or triggers remote GitHub Actions / Buildkite workflows, executes bounded (<5s) local checks verifying `.decapod/governance.json` structural sections (`claims`, `sections.plan`, `sections.trajectory`, plus spec reviews and checkpoints matching `assets/tools/source_ci/pre-build-validate.sh`) and running `cargo fmt --all -- --check` when Rust sources changed in `accepted_base..HEAD` and `cargo`/`rustfmt` are available locally. Returns exact actionable error codes (`LOCAL_PREFLIGHT_GOVERNANCE_FAILED`, `LOCAL_PREFLIGHT_FMT_FAILED`) and recovery commands while remaining strictly fail-fast (never granting `publication_ready: true` — remote source-CI remains the sole publication authority).
- **Automated release archive CLI subcommand-surface parity gate (`#2849`, `assets/tools/verify_release_cli_parity.sh`, `src/decapod/core/readiness_profile.rs`, `tests/fixtures/release-cli-parity-2849.yml`, `tests/release_cli_parity_2849.rs`)**: Ships an executable, fail-closed verification gate (`assets/tools/verify_release_cli_parity.sh`) that extracts release archives (`.tar.xz`, `.tar.gz`, `.zip`) or inspects a direct binary (natively or inside `--docker-image debian:bookworm-slim`), validates `decapod --version`, `decapod capabilities --format json` schema and optional CI `--reference-binary` subsystem/capability parity, and verifies every required and `src/decapod/cli.rs`-declared public top-level subcommand appears in `--help` and exits `0` on `<subcommand> --help` (`RELEASE_CLI_PARITY_FAILED`). Stages the reviewed Step-2 `.github/workflows/release.yml` activation fixture (`tests/fixtures/release-cli-parity-2849.yml`) and admits its exact SHA-256 digest (`RELEASE_CLI_PARITY_WORKFLOW_DIGEST`) in `readiness_profile.rs` under Decapod's two-step workflow governance contract so the active release workflow stays unchanged until the updated controller ships.

## Canonical Definition of Intent-First Engineering, The Right to Leave & Everyday Agent Workflow (#2668, #2828)

Establishes the canonical four-paragraph definition of intent-first engineering verbatim at the opening of `docs/book/src/concepts/intent.md`, makes Decapod Labs' **The right to leave** principle concrete across `README.md`, `docs/book/src/concepts/interoperability.md`, and `docs/book/src/workflows/clean-clone-continuity.md`, explains Decapod through the everyday prompt-driven workflow and plain-English FAQ (`#2828`), and enforces the unambiguous human/agent documentation boundary across human-facing book chapters and `README.md` without modifying runtime code or `.github/workflows/`:

- **Canonical intent definition & assurance framing (`docs/book/src/concepts/intent.md`)**: Preserves the four canonical intent paragraphs verbatim at the opening, distinguishes governance as mechanism from convergence as objective (labeling comparative convergence claims and the long-horizon governance thesis explicitly as falsifiable theses rather than proven guarantees), grounds continuity in repository-owned state independent of human memory or AI provider, illustrates intent-first (not specification-free) progression (`sparse intent -> initial hypothesis -> incremental delivery -> new knowledge -> spec reconciliation -> corrected outcome`), and clarifies complementary durable boundaries across knowledge, optional issue trackers, and Decapod custody (separating proof of governed admission, proof of substantive outcome, and model self-report).
- **The right to leave (`README.md`, `docs/book/src/concepts/interoperability.md`, `docs/book/src/workflows/clean-clone-continuity.md`)**: Documents the principle that changing AI providers — or leaving Decapod Labs itself — leaves teams able to recover originating intent, rules, decisions, and evidence from plain committed Git files (`.decapod/governance.json`, `.decapod/managed/specs/*`, `.decapod/config.toml`), with a reproducible mid-task failed-check clean-clone handoff walkthrough and explicit limits (uncommitted work and write authority do not transfer, missing evidence remains unresolved, new commits require fresh applicable verification, and historical results remain visible).
- **Everyday workflow, 6 copyable prompts, Personal Memoria vs. shared knowledge & plain-English FAQ (`README.md`, `docs/book/src/quickstart.md`, `docs/book/src/concepts/faq.md`, `#2828`)**: Frames agent governance around human judgment and sensible defaults, provides the 6 copyable everyday user prompts, walks through a small real project change (failed check -> agent-led repair -> revision-bound inspectable evidence -> provider switch), distinguishes persistent user-owned Personal Memoria from shared repository-owned project knowledge, keeps `.decapod/OVERRIDE.md` minimal, documents agent-led reconciliation of existing Markdown instructions, parallel custody/worktree isolation, and MIT-licensed free offline local-first OSS privacy disclosures, and provides a compact plain-English FAQ.
- **Unmistakable agent-interface boundary (`README.md`, `docs/book/src/{index,quickstart,introduction,mental-model}.md`, `docs/book/src/workflows/{single-agent,multi-agent,clean-clone-continuity}.md`, `docs/book/src/concepts/{intent,interoperability,agent-first,faq}.md`)**: States unmistakably that humans do not interface with Decapod on the CLI — Decapod is an agent interface operated autonomously by coding agents — stripping human-facing `decapod <subcommand>` CLI walkthrough tutorials while preserving human install commands, `"use decapod in this repo"`, plain `git`/`jq` and Darkmatter inspection, and all `tests/doc_alignment.rs` / `tests/docs_manifest_parity.rs` invariants.

## Public Documentation Selective-Disclosure Boundary & Alignment Tests (`feat_01maw3st295xprdf`)

Tightens public documentation surfaces across `DecapodLabs/decapod` so external readers and agents see accurate, interface-level contracts without leaking private repository URLs, internal server filenames or migration numbers, or internal tracker references, and enforces that boundary permanently in `tests/doc_alignment.rs`:

- **Datastore, security, and architecture public boundary cleanup (`docs/datastore-v2/*.md`, `docs/encoding-compatibility.md`, `docs/security-assurance-matrix.md`, `docs/architecture/*.md`, `docs/cloud-repository-billing.md`, `docs/book/src/reference/propodus.md`)**: Strips direct private repository permalinks, internal Go/SQL filenames, unreleased internal physical-normalization roadmaps, private issue links, and internal tracker numbers while preserving all interface-level contracts, honest assurance classifications, snapshot schema invariants (`decapod.darkmatter-readonly-snapshot.v1`), and legacy environment-variable compatibility notes (`DECAPOD_PROPODUS_API_URL`). Updates `tests/datastore_encoding_compat_1937.rs` in tandem with `docs/encoding-compatibility.md`.
- **Permanent selective-disclosure doc test (`tests/doc_alignment.rs::test_public_docs_selective_disclosure_boundary`)**: Scans `README.md`, `docs/agent/*.md`, `docs/book/src/**/*.md`, `docs/datastore-v2/*.md`, `docs/encoding-compatibility.md`, `docs/security-assurance-matrix.md`, and `docs/architecture/*.md` against restricted private-repository URLs/issue links and internal doctrine markers, qualified with both synthetic negative controls and legitimate public technical positive controls.

## Honest Completion, Archival & Unknown-Prerequisite Semantics Across Task Adapters & Isolated Sidecar Proof Retention (#2479, #2781)

Preserves truthful completion, archival, and prerequisite readiness across Rust work-claim reads and task adapters (`#2479`) and retains commit-bound task validation proof when required validation runs in an isolated environment or sidecar-backed repository (`#2781`):

- **Unfinished archival separation & non-fabricating completion (`#2479`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_migrate.rs`, `src/decapod/core/todo_state.rs`, `src/decapod/core/fleet_coord.rs`, `src/decapod/core/work_claim.rs`)**: Archiving an unfinished task records it in `ActiveFrontierState.archived_ids` (never `completed_ids`) with `verification_status: Some("ARCHIVED")` so unfinished archival never satisfies dependent prerequisites or verified readiness. Both `"done"` and `"completed"` normalize to terminal completion semantics (`Completed` only with valid proof, `Blocked` when proof is missing/stale), `"archived"` maps to `Abandoned`, and unsupported statuses map to `WorkClaimStatus::Unknown`.
- **Fail-closed unobserved prerequisite state & coherent observation (`#2479`, `src/decapod/core/fleet_coord.rs`, `src/decapod/core/work_claim.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/todo_state.rs`)**: Introduces `DependencyReadinessState::Unobserved` as the default when prerequisites were not queried (removing the implicit `Ready` deserialization default), rejects torn reads across frontier/lease/governance refs or SQLite mutations (`WORK_CLAIM_OBSERVATION_CHANGED`), and preserves conflicting prerequisite observations order-independently.
- **Sidecar & isolated-environment commit-bound task proof retention & loss of applicability (`#2781`, `src/decapod/core/validation_history.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_backend.rs`, `src/decapod/core/todo_state.rs`)**: Routes sidecar validation history to Glacier `ControlPlane` (`refs/decapod/governance/verification`) with idempotent duplicate delivery and fail-closed conflict/push-failure rejection; eliminates fabricated `"sha256:state-validated:..."` proof digests in `complete_task_state`; enforces active exclusive lease custody before validation (`DETACHED_VALIDATION_AUTHORITY`); and binds task completion receipts to candidate commit SHA, validation record ID/digest, canonical repository identity, and binding requirement version (`req:in_force:<rule>` / `req:pinned:<rule>@<version>`), so revocation, supersession, cross-repo reuse, or effective requirement replacement immediately withdraws dependent readiness without rewriting history.

## Multi-GiB Snapshot Materialization Budgets (#2817), Auditable Owner-Authorized Dual-Root Contract Transitions (#2818) & Go Package-Selector Verifier Scoping (#2821)

Resolves three validation-correctness kernel issues affecting large repositories, intentional owner-authorized breaking behavioral migrations, and Go dual-root repositories while preserving Decapod's bounded execution, isolation, and fail-closed verification defaults:

- **Differentiated bounded Git query timeouts & rich diagnostics (`#2817`, `src/decapod/core/native_proof.rs`, `src/decapod/core/native_proof/snapshot.rs`)**: Separates lightweight Git metadata queries (`rev-parse`, `ls-tree`, `diff-tree`, `ls-files`, `for-each-ref`, `cat-file`, etc., capped at `METADATA_GIT_QUERY_TIMEOUT = 60s`) from heavy object-materialization operations (`bundle create/unbundle/verify`, `archive`, `checkout`, `read-tree`, `hash-object`, `index-pack`, `pack-objects`, `unpack-objects`, capped at `MATERIALIZATION_GIT_QUERY_TIMEOUT = 300s`), always clamped to `Budget::remaining()`, and replaces opaque `TimedOut` diagnostics with exact failing Git subcommand (`args[0..2]`), query class, exit status, `elapsed_ms`, and `timeout_ms`.
- **Fail-closed, exact-tuple owner-authorized Layer B contract transitions (`#2818`, `src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/plugins/policy.rs`, `src/decapod/lib.rs`)**: Preserves default fail-closed `ACCEPTED_BASE_VERIFIER_FAILED` (`OverrideEligibility::NonOverridable`) for all unapproved test edits while introducing an auditable, independently authenticated human/owner contract-transition mechanism (`scope = "repo.pr-readiness.v1.contract-transition"`, `decapod govern policy contract-transition {prepare,sign,consume,status}`, and `DECAPOD_CONTRACT_TRANSITION_APPROVAL`). Transitions bind exact `accepted_base_sha`, non-forbidden retired verifier path(s), exact candidate replacement file SHA-256 digest(s), verified non-agent human `authorizing_principal` + `authority_basis`, and non-empty `reason`; Layer B excludes only the approved retired path(s) from the Pass 1 overlay while continuing to overlay all unlisted modified verifiers, enforce `package.json` scripts and Layer A monotonic proof commands, execute 100% of Pass 2 proof commands against the candidate replacement verifier, and preserve transition provenance in `dual-root-contract-transition.json` and `completion/native-readiness-receipt.json`.
- **Go recursive package-selector recognition & mixed-directory verifier scoping (`#2821`, `src/decapod/core/repository_profile.rs`)**: Recognizes Go recursive package selectors (`./...`, `...`, `<dir>/...`, `./<dir>/...`) in `missing_legacy_runner_entries` and `candidate_command_path_tokens` so `build`, `go-test`, and `go-vet` remain intact for Pass 1 dual-root execution, and restricts mixed source/package directory arguments passed to generic suite runners (such as `go test ./internal/backend`) strictly to verifier/test files (`*_test.go`, `testdata/*`, `*.test.*`, etc.) so Pass 1 never reverts candidate production implementation files back to `accepted_base_sha`.

## Remote knowledge revision (#2795)

A disconnected checkout can point at a different commit from the accepted branch. A consumer needs to ask for the hosted revision explicitly before comparing its local knowledge, even when both clients use the same branch name.

## Completion, proof and current custody (#2479, #2781, #2596)

An operator can tell whether a task ended, whether its proof is independently available and whether the current actor can resume. A positive answer to one question does not settle the others. An observed empty prerequisite list must be distinguishable from a graph that was never read.

## Local setup and lease handoff (#2755, #2589, #2780)

A receiving agent needs a strictly later lease generation. A project owner can preview the selected setup changes and preserve existing instructions and backups. Neither a preview nor a handoff packet grants permission to act. Reviewers should see release mismatches before recording a decision. Local container proofs must be able to read the same accepted policy at the same branch as the host (#2774, #2785).

## Measured optional excerpts

A caller with a small working context can bound advisory excerpts while preserving the authoritative instructions for the current operation. A selected excerpt carries no evidence that a host delivered it or that an agent used it.

## Spec review during accepted merges (#2658)

A reviewer resolving an accepted change can review the resulting source before committing the merge. The same source must pass the same comparison in a clean checkout. A later change requires fresh review.

## Validation DX Hardening (#2758–#2763), Mandatory Local Validation Before GitHub PR Submission & Accepted `skip_validation` Opt-In

## Marketplace plugin workflows

Engineers can supply structured input to an installed plugin without placing its contents in process arguments. The operation in the receipt must describe the operation sent to the plugin.

## Host Marketplace, `SKILL.md` Local Conformance, Live Governed Plugin Execution & Canonical Replacement Route Table (#2765, #2768, #2816, #2803)

Delivers Decapod's complete host-side plugin authoring, clean-client acquisition, governed live execution, and audited legacy-to-Official replacement routing while preserving offline free local Ring-0 governance, zero commercial authority over project readiness (`grants_readiness = false`), and strict fail-closed trust boundaries:

- **Self-contained `SKILL.md` local author preview & conformance fixture (`#2765`, `src/decapod/core/plugin_sdk.rs`, `assets/fixtures/skill_author_conformance/`)**: Lets independent developers preview interpreted metadata, content SHA-256 digest, requested capabilities, platform compatibility, inert text audit, and actionable validation errors offline via `decapod ext skill-preview <PATH>` before any account or upload. Exercises read-only skills through the exact `decapod.plugin-capabilities.v1` and `decapod.plugin.rpc.v1` schemas (preserving `#2782` inert continuation replay semantics), proves command-like/privileged/readiness-claim prose stays strictly inert, rejects multi-file directories, scripts, local dependency links, undeclared resources, ambiguous/unsupported frontmatter, and changed digests, and explicitly distinguishes `valid_author_draft` vs `conforming_dev_build` vs `admitted_installed_release` (supplied solely by `#2764`/`#2768`).
- **Clean-client acquisition, time-at-admission, single-flight concurrency & atomic rollback (`#2768`, `src/decapod/core/marketplace.rs`)**: Preserves the `MARKET_ROOTS_UNPROVISIONED` negative control whenever production roots are unprovisioned (never hardcoding test keys in `marketplace::platform_pins()`), re-samples wall clock at admission *after* download completes (failing closed on grant expiry during slow transfer while admitting valid grants issued after transfer started), enforces cooperative mid-transfer cancellation, per-listing exclusive `fs2` single-flight locking (deduplicating concurrent requests for the same version to one download), target resource SHA-256 verification, atomic rollback preserving the prior verified version on failed updates, account-switch isolation, and independent plugin removal/revocation.
- **Governed live `decapod.plugin.rpc.v1` execution host, `[plugins]` pins, `decapod plugin` alias, idempotent sync & mid-run refund isolation (`#2816`, `src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/marketplace.rs`)**: Adds `visible_aliases = ["plugin", "plugins"]` on `Command::Marketplace`, optional secret-free `[plugins]` (`enabled`, `pins`, `provider_overrides`) in `.decapod/config.toml`, idempotent `decapod plugin sync --repo` (zero second download, non-mutating conflict/incompatibility reporting), ONE admitted `decapod.plugin.rpc.v1` execution host (`decapod plugin run` + automatic routing of extracted commands/RPCs) launching TOCTOU-proof `0500` verified ephemeral copies across concurrent updates/removals under scrubbed env/zero-egress/wall-time/bounded-output isolation, post-execution mid-run refund/revocation rechecks withholding in-flight results for revoked creators without disturbing unrelated plugins, and offline-verifiable `decapod.plugin-run-receipt.v1` receipts (`decapod plugin verify-receipt`) with zero execution, network, or state mutation after uninstall.
- **Explicit Canonical Operation-to-Replacement Route Table & preserved Ring-0 `govern watcher run` (`src/decapod/core/extracted_plugins.rs`, `src/decapod/core/watcher.rs`)**: Replaces vague `decapod.plugin.*` hints with an audited table covering all 18 baseline optional modules, 16 CLI prefixes, 12 RPC prefixes, and indirect callers (`ambient_learning`, `knowledge_outcome`), explicitly distinguishing `official.qa-suite@1.0.0` (`qa.selective_test_plan`, default for `decapod qa selective-test`) from `official.fleet-ops@1.0.0` (`fleet.plan_selective_tests`, selectable via `[plugins.provider_overrides]`), restoring offline one-shot `decapod govern watcher run` in Ring-0 alongside mandatory `decapod eval`, and proving live clean-machine `official.handoff@1.0.0` discovery, acquisition, execution, offline verification after removal, and second-device restore.

## Tier 1 Legacy Rip-Out: Permanent Removal of 18 Bundled Plugins, `tiktoken-rs` & `bundled-constitution` (#2803)

Permanently removes the 18 extracted legacy bundled plugin modules (`-770.5 KB` / `-20,504 LOC`), the `tiktoken-rs` optional dependency (`-5` Cargo crates), and both transition rollback Cargo features (`legacy-bundled-plugins` and `bundled-constitution`) now that all 12 Official Plugins and `$HOME/.local/decapod/constitution` are compiled, signed, verified, and enabled:

- **Permanent 18-module plugin deletion (`src/decapod/plugins/{eval,decide,aptitude,ambient_learning,reflex,internalize,lcm,cron,primitives,selective_test,knowledge_outcome,map_ops,context,watcher,workflow,archive,feedback,gatling}.rs`)**: Deletes all 18 legacy source files (`20,504 LOC`, `770,500 B`) and all dead `#[cfg(feature = "legacy-bundled-plugins")]` blocks across `src/decapod/{plugins/mod.rs,subsystems.rs,cli.rs,lib.rs,constitution/methodology.rs,core/{rpc,validate,todo,workspace,docs_cli,inquisition/impact,extracted_plugins}.rs}` while strictly preserving all 9 Ring-0 retained plugins (`container`, `doctor`, `federation`, `federation_ext`, `health`, `knowledge`, `memoria_bridge`, `policy`, `verify`), read-only historical decision replay (`src/decapod/core/decide_compat.rs`), and typed `OPTIONAL_PLUGIN_NOT_INSTALLED` guidance (`src/decapod/core/extracted_plugins.rs`) pointing to `decapod plugin install <plugin_id>`.
- **`tiktoken-rs` and legacy Cargo feature removal (`Cargo.toml`, `Cargo.lock`, `MODULE.bazel.lock`, `assets/build/compress_constitution.rs`)**: Permanently removes `tiktoken-rs`, `legacy-bundled-plugins`, and `bundled-constitution` from `Cargo.toml`, synchronizes `Cargo.lock` and `MODULE.bazel.lock`, and removes the `CARGO_FEATURE_BUNDLED_CONSTITUTION` build-time embedding branch from `assets/build/compress_constitution.rs` (`BUNDLED_CONSTITUTION_INCLUDED = false`, `BUNDLED_CONSTITUTION_NODE_COUNT = 0`) while keeping `assets/constitution.json` on disk (excluded from crate packaging) for `.github/workflows/constitution-sync.yml` (`constitution-schema`) and 241-node Memoria equivalence tests (`tests/constitution_memoria_qualification_2767.rs`).
- **Legacy test suite cleanup (`tests/`)**: Deletes 8 legacy-only integration test files (`tests/{eval_kernel,lcm_determinism,ambient_learning_e2e_2625,epistemic_history_conflict_2626,outcome_attribution_replay_2627,decision_version_trace_2494,causal_graph_inquisition_2446_2447,regression_fixture_qualification_2696}.rs`), converts `tests/plugins/{aptitude,decide,internalize}.rs` into slim extracted-plugin contract tests (preserving Bazel `selective-plugins` target compatibility), and strips dead `#[cfg(feature = "legacy-bundled-plugins" | "bundled-constitution")]` blocks across 13 remaining test suites.

## Wave 2A/2B Reconciliation & Immutable, Signed, Revision-Pinned Memoria Constitution Provider (#2767, #2766)

Reconciles Wave 2A (`#2764`, `#2765`, `#2768`, `#2769`, `#2775`, `#2782` — public marketplace installer, plugin SDK/simulator, sidecar machine leases, bounded optional discovery, and interrupted-work continuation) with Wave 2B (`#2766`, `#2767` — slim local kernel and decoupled Constitution provider) on top of `origin/master`, and delivers the immutable, Ed25519-signed, revision-pinned Git-backed Memoria Constitution provider strictly outside repositories and `<repo>.decapod` sidecars:

- **Host-local immutable Memoria Constitution store (`src/decapod/core/constitution_memoria.rs`, `#2767`)**: Stores the optional 241-node Constitution doctrine corpus in a read-only bare Git Memoria repository at `$HOME/.local/decapod/constitution` (overrideable via `DECAPOD_CONSTITUTION_HOME`, validated outside source repositories and `<repo>.decapod` sidecars via `marketplace::validate_store_outside_repo_and_sidecar`), converting `assets/constitution.json` into fixed 16..=256-byte Memoria v2 datagrams with 14D metadata (`note-data/<u32>`), SHA-256 verified `AuxiliaryRecord` bodies (`note-data/aux/<u32>.json`) carrying stable `external_id`s and typed edges, and an Ed25519-signed `ConstitutionCorpusManifest` (`decapod.constitution.memoria-corpus.v1`).
- **100% 1:1 behavioral equivalence & measured resource footprint (`tests/constitution_memoria_qualification_2767.rs`)**: Verifies all 241 directives match `assets/constitution.json` 1:1 across IDs, content, metadata, graph links, deterministic mandatory applicability, `.decapod/OVERRIDE.md` precedence, deterministic search, and data-only provenance receipts (`data_only: true`, `grants_readiness: false`), while reducing installed corpus footprint (`3,082,692` B raw JSON -> `1,248,546` B immutable bare Memoria repo, 2.47x smaller) and delivering single directives (`10,811` B, ~2,702 tokens vs ~770,673 full corpus) with `292.69 ms` verified cold start and `6 µs` p50 / `11 µs` p95 query latency.
- **Explicit separation of current admission vs historical verification (`admit_active_revision`, `verify_historical_revision`)**: Atomic staging (`~/.local/decapod/.constitution-staging/<rev>-<nonce>`) and CAS ref promotion (`atomic_update_refs_local`) protect prior known-good revisions on interrupted or failed updates; revoked or uninstalled releases fail closed for current work when pinned/required while remaining cryptographically verifiable offline for historical replay (`admissible_for_current_work: false`).

## Slim Local Kernel & Versioned Constitution Content Provider Extraction (#2766, #2767)

Delivers a materially smaller, faster default local Decapod governance kernel that completes a full governed engineering change end-to-end offline with zero optional plugins while extracting the 3.08 MB embedded doctrine corpus behind a cryptographically signed, versioned Constitution content provider (`decapod.plugin.rpc.v1`) and retaining opt-in compile-time rollback features (`legacy-bundled-plugins`, `bundled-constitution`) without weakening any governance, custody, prompt-safety, proof, or offline invariant:

- **Slim local kernel boundary (`#2766`, `docs/architecture/kernel-slimming-baseline.md`, `src/decapod/plugins/mod.rs`, `src/decapod/core/extracted_plugins.rs`, `src/decapod/core/decide_compat.rs`)**: Keeps all 9 mandatory kernel plugin modules (`policy`, `verify`, `container`, `health`, `doctor`, `memoria_bridge`, `knowledge`, `federation`, `federation_ext`) plus mandatory prompt safety (`core/agent_eval.rs`) unconditionally compiled, deletes dead deprecated `heartbeat.rs` (113 LOC, 0 callers), gates 18 optional plugin modules (`eval`, `decide`, `aptitude`, `ambient_learning`, `internalize`, `reflex`, `lcm`, `cron`, `primitives`, `selective_test`, `knowledge_outcome`, `map_ops`, `context`, `workflow`, `watcher`, `archive`, `feedback`, `gatling`; 20,451 LOC) and `tiktoken-rs` (8.19 MiB rlib + multi-MB BPE vocabularies, dropping 5 crates `244 -> 239`) behind default-off Cargo feature `legacy-bundled-plugins`, preserves read-only historical decision provenance replay via `core/decide_compat.rs`, trims advertised subsystems (`12 -> 9`) and CLI/RPC surfaces so every advertised command is kernel-backed, and returns typed `OPTIONAL_PLUGIN_NOT_INSTALLED` / `DEPRECATED_COMMAND_REMOVED` migration diagnostics when removed optional commands or RPCs are invoked.
- **Constitution extraction & signed versioned content provider (`#2767`, `assets/build/compress_constitution.rs`, `assets/kernel_orientation.json`, `assets/constitution_directive_ids.json`, `src/decapod/core/constitution_provider.rs`, `src/decapod/core/assets.rs`)**: Stops embedding the 3.08 MB 241-node `assets/constitution.json` in the default slim binary (reducing `$OUT_DIR/constitution_compressed.rs` by `87.83%`, `4.52 MiB -> 563.79 KiB`, and `target/release/decapod` by `4.34 MiB`, `46.44 MiB -> 42.11 MiB`) while always embedding `core/KERNEL_ORIENTATION` (`4,162` B with deterministic SHA-256 digest), all 12 `docs/agent/*.md` working orientation docs, `CHANGELOG.md`, and the 241 historical directive ID names (`6,738` B, zero doctrine prose) so `.decapod/OVERRIDE.md` compatibility stays intact offline. Decouples hard bootstrap expectations of `core/DECAPOD` across `docs ingest`, `agent.init`, `context.resolve`, `validate`, MCP (`decapod://constitution/core/KERNEL_ORIENTATION`), and entrypoint templates, while introducing an Ed25519-signed compiled plugin provider interface over `decapod.plugin.rpc.v1` supporting per-project `[constitution]` version/digest pinning, revocation, atomic upgrade/rollback, `.decapod/OVERRIDE.md` overlay composition, and strict data-only enforcement.

## Cloud Crate-Graph Inversion & Unified Memoria Cloud Backend (`#2725` Part 2)

Completes Part 2 of `#2725` by inverting Decapod's datastore dependency graph (`decapod -> memoria-core = "=0.5.0" -> dactyl-db = "=0.30.0" -> propodus`) and unifying hosted `[repo].backend = "darkmatter"` (and accepted alias `"cloud"`) onto `memoria-core`'s S3-style cloud object/ledger/archive/CAS-ref storage backend while keeping Part 1's free offline `[repo].backend = "local"` (`<parent>/<project>.decapod` Memoria sidecar) and legacy SQLite compatibility 100% intact:

- **Pure crate-graph inversion (`Cargo.toml`, `Cargo.lock`, `MODULE.bazel.lock`, `src/decapod/lib.rs`, `assets/tools/cascade-upgrade-deps.py`, `tests/release_dependency_policy.rs`)**: Removes the direct `dactyl-db` dependency from `Cargo.toml`, pins `memoria-core = { version = "=0.5.0", features = ["cloud-dactyl", "data-handler-sqlite", "data-handler-neon"] }` with `supabase-cloud = ["memoria-core/data-handler-supabase"]`, re-exports `memoria_core::data_handler` (and compatibility alias `dactyl_db`) strictly through `memoria-core`, migrates all `src/` and `tests/` imports to `memoria_core::data_handler::*`, and adapts `assets/tools/cascade-upgrade-deps.py` (`v2`) so `Cargo.toml` manages `memoria-core` directly while continuing to resolve, verify, and synchronize transitive `dactyl-db` across `Cargo.lock`, `tests/release_dependency_policy.rs`, and `.decapod/managed/specs/INTERFACES.md`. Note: `memoria-core 0.5.0` published on crates.io pins `dactyl-db = "=0.30.0"` (identical Memoria cloud transport APIs to `0.30.1`), yielding a single transitive `dactyl-db = "0.30.0"` lock entry with zero duplicate versions.
- **Unified Darkmatter/Cloud Memoria storage (`src/decapod/core/memoria_cloud.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_runtime.rs`, `src/decapod/core/todo.rs`, `src/decapod/plugins/{knowledge,policy,memoria_bridge}.rs`)**: Routes `[repo].backend = "darkmatter"` (and alias `"cloud"`, emitting canonical `"darkmatter"`) through `SidecarStateRepo::open_cloud_memoria` -> `MemoriaCloudDriver` -> `memoria_core::storage_backend::CloudObjectStoreBackend<DecapodCloudRpcTransport>` -> `memoria_core::dactyl_transport::DactylCloudTransport` -> `dactyl-db` `CloudConnector::{memoria_commit, memoria_read, memoria_reconcile_commit}` -> Propodus Migration 136/137 (`propodus_memoria_write_v1` / `propodus_memoria_read_v1`) + DPoP. Eliminates obsolete `.git` storage gates and local `decapod.db` / `<repo>.decapod` creation in Darkmatter mode while preserving fail-closed authentication (`CLOUD_PRINCIPAL_UNVERIFIED` / `RestartRequired` 401 session revocation, strict origin URI validation rejecting credential-bearing URIs, cross-repo scope isolation, and invoking-workspace routing in mixed worktrees).
- **Offline & loopback Propodus wire verification (`tests/darkmatter_memoria_cloud.rs`, `tests/common/cloud_managed_scenarios.rs`, `tests/cloud_cli_boundary.rs`, `tests/cloud_dpop_e2e_1878.rs`)**: Proves both `"darkmatter"` and `"cloud"` aliases execute full todo, knowledge, Plane 2/3 authority-wall, 1-RTT indexed `RecordLookupQuery`, hash-chained ledger, and 1 MiB chunked archive batching (`DecapodLabs/memoria#257`) end-to-end against loopback Propodus wire endpoints with zero live production mutations, zero `.git` directory, zero `decapod.db`, and fail-closed SHA-256 tamper and unauthenticated rejections.

## First-Class Embedded `decapod memoria` CLI & Embedded `memoria-core` Version Reporting

Guarantees that every `decapod` binary — including inside self-contained Darkmatter bundles — ships with Memoria knowledge operations built in directly via the acyclic pure-Rust `memoria-core` library (zero cyclic dependency on `memoria-ai`) and advertises its exact compiled `memoria-core` version across system and capability discovery surfaces:

- **Embedded `memoria-core` version & capability reporting (`src/decapod/core/memoria_cli.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**: Extends `decapod system version` with `--format {text,json}` (preserving backwards-compatible `Decapod version: <ver>\n` output in text mode while reporting `Embedded Memoria core: <ver>`, and emitting `version`, `memoria_core_version`, `memoria_core`, and `memoria` metadata in JSON mode with zero `.decapod/` writes) and adds `memoria_core_version`, `memoria` (`EmbeddedMemoriaInfo`), capability `memoria.embedded`, and subsystem `memoria` to `decapod capabilities --format json`.
- **First-class `decapod memoria` CLI entrypoint (`src/decapod/cli.rs`, `src/decapod/core/memoria_cli.rs`, `tests/memoria_cli_integration.rs`)**: Adds `decapod memoria {version|discover|schema|init|status|remember|recall|search|exec}` operating directly on repository-owned `.decapod/memoria/` (`RepoMemoriaStore`) or external Git-native Memoria stores (`--store <PATH>` / `MEMORIA_STORE` via `memoria_core::engine::MemoriaEngine`) without requiring a standalone `memoria` binary on `PATH`, while providing fail-closed, checkout-isolated transparent handoff (`decapod memoria exec -- <ARGS...>`) to a verified standalone `memoria` binary when installed.

## Cross-Repo Release Cascade v2 Step-2 Live Workflow Activation (`cicd_01matfabfjfjktah`)

Completes **Step 2** of Decapod's two-step governed v2 release cascade rollout on top of `v0.204.1` (which shipped Step-1 v2 controller admission and the `memoria-core -> dactyl-db` upgrader in `#2741` and cut `v0.204.1` in `#2777`), activating both hardened v2 standalone non-PR cascade workflows live under `.github/workflows/` without modifying `.github/workflows/release.yml`, `.github/workflows/ci.yml`, or altering PR readiness obligations:

- **Live release cascade emitter v2 (`.github/workflows/emit-release-cascade.yml`, `sha256:402ef104...`)**: Activated byte-identically from `tests/fixtures/emit-release-cascade.yml`, minting independent per-target GitHub App tokens for `pincher`, `darkmatter`, and `homebrew-tap` (`continue-on-error: true`) so missing App installations never block other targets.
- **Live downstream dependency cascade upgrader v2 (`.github/workflows/cascade-upgrade.yml`, `sha256:4c1d9b62...`)**: Activated byte-identically from `tests/fixtures/cascade-upgrade.yml`, enforcing `memoria-core` as canonical upstream driver, synchronizing `MODULE.bazel.lock` via Bazelisk `v1.26.0`, refreshing living specs and `.decapod/governance.json` checkpoints with pinned `decapod`, and committing verified signatures via GitHub GraphQL `createCommitOnBranch` with `fix(deps): cascade upgrade (...)` titles.
- **Inventory parity & `v0.204.1` reconciliation (`tests/source_ci_profile_policy.rs`, `assets/tools/test_cascade_upgrade_deps.py`, `.decapod/config.toml`)**: Registers both active non-PR workflows in the 12-workflow source inventory, verifies live-vs-fixture SHA-256 byte identity, reconciles `reviewed_sources_digest`, and refreshes `v0.204.1` managed projections.

## Cross-Repo Release Cascade v2 Step-1 Admission & `dactyl -

> memoria -> decapod` Upgrader (`cicd_01marb4dgcjf7754`)

Hardens Decapod's cross-repository release cascade contract (`dactyl -> memoria -> decapod -> darkmatter`) under Decapod's strict two-step governed workflow rollout on top of `v0.204.0` without activating unhardened v1 workflows or modifying `.github/workflows/*.yml`, `.github/actions/*`, `src/decapod/core/validate.rs`, or `src/decapod/core/release_metadata.rs`:

- **Diamond-safe `memoria-core` canonical upgrader (`assets/tools/cascade-upgrade-deps.py`, `assets/tools/test_cascade_upgrade_deps.py`)**: Enforces `DecapodLabs/memoria` (`memoria-core`) as the sole upstream driver so `dactyl-db` never advances ahead of `memoria-core`'s declared exact `=X.Y.Z` crates.io dependency; verifies non-yanked `crates.io` + `DecapodLabs/dactyl` GitHub Release parity for the exact declared `dactyl-db` version; adds `--update-bazel-lock` (`MODULE.bazel.lock`) and bounded `.decapod/managed/specs/INTERFACES.md` (`<!-- decapod-upstream-pins:start/end -->`) synchronization with full rollback safety.
- **Hardened Step-1 v2 workflow fixtures & controller admission (`src/decapod/core/readiness_profile.rs`, `tests/fixtures/{emit-release-cascade,cascade-upgrade}.yml`)**: Admits `emit-release-cascade.yml` v2 (`sha256:402ef104...`, per-target GitHub App token minting for `pincher`, `darkmatter`, and `homebrew-tap` individually so a missing installation on one repo never blocks dispatch to the others) and `cascade-upgrade.yml` v2 (`sha256:4c1d9b62...`, `fix(deps):` PR/commit titles to trigger `release-plz`, pinned Bazelisk `v1.26.0` + `--update-bazel-lock`, SHA-256-verified pinned `decapod` binary refreshing specs, reconciling `reviewed_sources_digest`, and recording valid `.decapod/governance.json` claim/plan/trajectory/spec-reviews/checkpoint, and GraphQL `createCommitOnBranch` verified signatures).
- **Clean two-step controller cut (`v0.204.1`)**: Keeping `.github/workflows/` unchanged in this PR allows `decapod v0.204.0` validation to pass cleanly (`publication_ready: true`) while cutting `v0.204.1` via `fix(release):`, unblocking immediate byte-for-byte Step-2 workflow activation in the follow-up PR.

## Canonical `[repo].backend = "local"` Convergence on `<project>.decapod` Memoria Sidecar & Lift-and-Shift ETL Cutover (#2725, #2722)

Converges Decapod's default free offline repository backend (`[repo].backend = "local"`) directly onto the Git-native `<parent>/<project>.decapod` Memoria sidecar powered by `memoria-core` + host-local Plane 4 `witnesses.db`, while preserving zero-data-loss legacy SQLite detection, explicit `"sqlite"` opt-in/rollback, and compatible `"state"` / `"sidecar"` / `"cloud"` / `"darkmatter"` aliases without modifying `Cargo.toml`, `Cargo.lock`, or `.github/workflows/*.yml`:

- **Canonical `[repo].backend = "local"` = Memoria sidecar (`src/decapod/cli.rs`, `src/decapod/core/backend.rs`, `src/decapod/core/state_backend.rs`, `src/decapod/core/state_runtime.rs`)**: Maps `[repo].backend = "local"` (with compatible aliases `"state"` and `"sidecar"`) to `<parent>/<project>.decapod` + Plane 4 `witnesses.db` so fresh `decapod init` writes `[repo].backend = "local"` + `[state].backend = "sidecar"` and creates zero `.decapod/data/decapod.db` files. Preserves `[repo].backend = "darkmatter"` (alias `"cloud"`) untouched and adds explicit `[repo].backend = "sqlite"` opt-in for pre-migration compatibility, legacy SQLite fixtures, and `decapod state rollback`.
- **Zero-data-loss legacy detection (`src/decapod/core/state_runtime.rs::effective_state_backend_for_project`, `has_legacy_unmigrated_sqlite_db`, `resolved_backend_status_label`)**: Existing repositories carrying `[repo].backend = "local"` (or omitting `[repo].backend`) with a pre-migration `.decapod/data/decapod.db` on disk and no `[state].backend = "sidecar"`, no `migration_receipt.json`, and no initialized `<parent>/<project>.decapod` remain safely readable in legacy SQLite compatibility mode until running `decapod state migrate`.
- **Verified lift-and-shift ETL cutover & rollback (`src/decapod/core/state_migrate.rs`, `src/decapod/lib.rs`)**: `decapod state migrate` freezes a streaming SHA-256 pre-v1 backup (`.decapod/data/decapod.db.pre-v1-backup`), exports all SQLite tables + `.decapod/memoria/` entries into `<parent>/<project>.decapod` and Plane 4 witnesses into `.decapod/data/witnesses.db`, runs independent read-back parity verification (`verify_migration` with isolated `HostWitnessStore`), persists `migration_receipt.json`, switches `.decapod/config.toml` to `[repo].backend = "local"` + `[state].backend = "sidecar"`, and retires active `.decapod/data/decapod.db` (plus `-wal`/`-shm`) once the frozen backup SHA-256 is re-verified. `decapod state rollback` restores `[repo].backend = "sqlite"` + `[state].backend = "sqlite"` and the exact SHA-256 backup without deleting `<parent>/<project>.decapod`.
- **Sidecar runtime parity (`src/decapod/core/governance_document/scope_reconciliation.rs`, `src/decapod/core/todo_state.rs`, `src/decapod/core/trace.rs`, `src/decapod/core/workunit.rs`, `src/decapod/plan_governance.rs`, `src/decapod/plugins/policy.rs`, `src/decapod/core/assurance.rs`, `src/decapod/lib.rs`)**: Eliminates remaining SQLite-initialization leaks across RPC handlers, knowledge/assurance/todo-handoff/workunit/trace paths, and enforces broker mutation policies uniformly across `todo archive` and `policy` commands in sidecar mode.

## Sidecar prerequisite observations (#2479)

A reader investigating an active task must see the prerequisites that belonged to that observation. Disappearance between reads cannot turn blocked work into ready work.

## Explicit prerequisite disposition (#2479)

An agent deciding whether work can begin needs evidence that prerequisites were observed. An explicit empty set can be ready. An incomplete response or a competing observation of a missing prerequisite must not establish readiness.

## Cross-Repo Release Cascade Step-1 Controller Admission & Downstream Dependency Auto-Updater (`data_01maqan6xdej0s4c`)

Prepares Decapod's governed two-step rollout into the cross-repository DecapodLabs release cascade as both an upstream publisher and a downstream consumer without modifying `.github/workflows/*.yml` or `release.yml`'s cargo-dist generated blocks in Step 1:

- **Step-1 reviewed finite readiness-profile admission (`src/decapod/core/readiness_profile.rs`, `src/decapod/core/init_reconciliation/mod.rs`, `src/decapod/core/readiness_profile/tests.rs`)**: Admits the two planned non-PR workflows (`.github/workflows/emit-release-cascade.yml` and `.github/workflows/cascade-upgrade.yml`) strictly at their exact reviewed SHA-256 digests (`EMIT_RELEASE_CASCADE_WORKFLOW_DIGEST`, `CASCADE_UPGRADE_WORKFLOW_DIGEST`) without changing any PR obligations or exclusions, and pins the exact staged workflow payloads under `tests/fixtures/emit-release-cascade.yml` and `tests/fixtures/cascade-upgrade.yml`. Once released in a controller cut, Step 2 can activate those exact workflows under `.github/workflows/` cleanly under `decapod.pr-readiness.v1`.
- **Zero-trust downstream dependency auto-updater (`assets/tools/cascade-upgrade-deps.py`, `assets/tools/test_cascade_upgrade_deps.py`)**: Independently queries `crates.io` and GitHub Releases for the latest stable non-draft, non-prerelease `dactyl-db` (`DecapodLabs/dactyl`) and `memoria-core` (`DecapodLabs/memoria`, also verifying `memoria-ai` parity), refuses downgrades (exit `4`) and incomplete/skewed upstreams (exit `3`), and with `--apply` deterministically updates `Cargo.toml`, refreshes `Cargo.lock` via `cargo update -p dactyl-db -p memoria-core`, and synchronizes the exact `Cargo.lock` SHA-256 checksums and versions in `tests/release_dependency_policy.rs`.
- **Staged Step-2 cascade workflow contracts (`tests/fixtures/emit-release-cascade.yml`, `tests/fixtures/cascade-upgrade.yml`)**: Verified offline by `assets/tools/test_cascade_upgrade_deps.py` and `readiness_profile::tests` for YAML validity, zero `pull_request` triggers, `env:`-only expression binding (no shell injection), non-failing `skipped_unconfigured` emitter behavior (`DecapodLabs/{pincher,darkmatter,homebrew-tap}`), and gated idempotent PR updates on `cascade/deps-upgrade`. Reconciles `.decapod/config.toml` `reviewed_sources_digest` for the added `assets/tools/` Python tooling while leaving `.github/workflows/*` identical to `origin/master`.

## Darkmatter Pro Purchase-First CLI Enrollment URLs, Onboarding Route & Public Docs Hygiene

Aligns Decapod's CLI-to-Darkmatter browser handoff URLs, user-facing diagnostics, and customer documentation with the canonical Darkmatter Pro onboarding destination while preserving Decapod's strict separation of concerns: free offline local (`backend = "local"`) and sidecar (`backend = "state"`) defaults remain untouched, server-owned pricing stays strictly outside the Rust CLI with zero hardcoded USD price tables, and MFA step-up URLs (`?step=mfa`) stay isolated from enrollment checkout parameters:

- **Canonical purchase-first CLI enrollment URLs (`src/decapod/core/cloud_client.rs`, `src/decapod/lib.rs`)**: Updates `CLOUD_PRICING_URL`, `CLOUD_SIGNUP_URL`, `pricing_enrollment_url`, and `signup_enrollment_url` to emit `https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=cli` (appending RFC 3986 encoded `&repo=<owner>%2F<repo>` for validated `<owner>/<repo>` slugs) and routes interactive `decapod init` / `cloud login` signup fallback links in `src/decapod/lib.rs` through `signup_enrollment_url` so query separators are never duplicated.
- **Elimination of dead zero-setup onboarding route (`src/decapod/core/cloud_zero_setup_onboarding.rs`)**: Replaces the retired `https://decapodlabs.ai/auth/github?repo=...&op=...` URLs in both unauthenticated fresh-clone and expired-session branches with the canonical Darkmatter Pro URL (`pricing_enrollment_url` + RFC 3986 encoded `&op=<operation_id>`), verified by unit and integration tests (`tests/cloud_zero_setup_onboarding_1896.rs`) asserting absence of `/auth/github`.
- **Diagnostic label & public documentation hygiene (`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_project.rs`, `docs/cloud-repository-billing.md`)**: Replaces stale `"Darkmatter Admin"` labels in user-facing CLI diagnostics with `"Darkmatter Settings"` / `"Darkmatter Pro"` while preserving non-admin purchase CTA suppression in `cloud_project::enrich_diagnostic`, confirms `README.md:31` already links to `https://decapodlabs.ai/`, and replaces internal backend codename prose in `docs/cloud-repository-billing.md` with `"the Darkmatter Pro cloud control plane"` without disturbing `docs/docs.json` navigation parity.

## Standard CLI Version Discovery, Local Container Candidate Recovery & Homebrew Quickstart Ordering (#2702, #2706)

Resolves GitHub issues `#2702` and `#2706` alongside the Homebrew-before-Cargo quickstart ordering fix without modifying `.github/workflows/*.yml` or `.decapod/config.toml`:

- **Zero-side-effect CLI version surface (`#2702`)**: Enables top-level `decapod --version`, `decapod -V`, and `decapod version` to print `env!("CARGO_PKG_VERSION")` and exit `0` outside any Git or Decapod repository without creating `.decapod/` state, requiring `decapod docs ingest` / `decapod session acquire`, or triggering clap's `v` (`validate`) suggestion.
- **Local container candidate recovery & AND-list exit propagation (`#2706`)**: Automatically resolves the trusted canonical repository root when `decapod auto container run` is invoked from a retained worktree without `--repo`, verifies live host task claims and binds a host-owned read-only container candidate custody attestation into the read-only policy view so fresh container clones pass authoring custody without granting `db.backup` or weakening host controls (strictly denying mismatched actor, branch, or SHA), and propagates nonzero command exit status—including non-final failed AND-list (`cmd1 && cmd2`) elements—before any checkpoint, publication, or cleanup post-processing.
- **Quickstart Homebrew ordering (`docs/book/src/quickstart.md`)**: Ensures `brew install decapodlabs/tap/decapod` appears cleanly ahead of Cargo (`cargo binstall` / `cargo install`) in the Install section to align with the docs portal publication checks.

## Direct Local-Operator Database Recovery & Governed `db.recover` Same-Parent Archive Contract (#2720)

Eliminates two compounding recovery bugs that deadlocked remediation of corrupted local SQLite `decapod.db` files while keeping every `#1590` and `#1776` governed-maintenance negative control intact:

- **Direct local-operator bootstrap recovery (`src/decapod/lib.rs`, `src/decapod/core/db_maintenance.rs`, `docs/agent/command-contracts.md`, `docs/agent/error-recovery.md`)**: Restores top-level `decapod data db {verify,backup,recover}` on a canonical protected `local`-backend main repository root when `DECAPOD_AGENT_ID` is unset and no governed flags (`--governed`, `--actor`, `--operation-id`, `--expected-policy-sha256`, `--delegated-grant-id`) are supplied—bypassing startup migrations and worktree-creation deadlocks when `decapod.db` is corrupt, while writing a redacted `local-operator` entry to `.decapod/data/maintenance/audit.ndjson` (`implies_validation_ready = false`). All agent processes (`DECAPOD_AGENT_ID` set), isolated `.decapod/workspaces/*` worktrees, `--governed` invocations, `data db maintain ...` / RPC surfaces, unmerged branches, and `backend = "darkmatter"` / `"state"` repositories remain strictly fail-closed under governed admission.
- **Governed `db.recover` same-parent archive validation (`src/decapod/core/db_maintenance.rs::validate_agent_recovery_archive_destination`, `run_maintain_recover`)**: Replaces `validate_agent_backup_destination` (which forced `.decapod/backups/` and unconditionally triggered Dactyl's `recovery_paths_must_share_parent` refusal) with strict `.decapod/data/` archive confinement so authorized owner `db.recover` succeeds end-to-end on supported Linux/Android platforms without overwriting active datastores, sidecars, or existing files.

## One-Command Homebrew Install, Agent-First Onboarding (`#2710`), Embedded Product Field Guide & `decapod onboarding` CLI

Blends Homebrew-first installation with `#2710` agent-first repository onboarding, a truthful versioned embedded product field guide, and a read-only `decapod onboarding` CLI entrypoint while preserving `decapod init`, `agent.init`, free offline local operation, and technical CLI reference compatibility:

- **One-command human onboarding (`README.md`, `docs/book/src/{index,quickstart,introduction,concepts/faq,configuration,reference/nix}.md`, `docs/docs.json`)**: Leads before the fold in `README.md` and across human-facing onboarding pages with the single install command `brew install DecapodLabs/tap/decapod`, followed immediately by pasting `use decapod in this repo` into the user's preferred coding agent and linking `https://decapodlabs.ai/docs/decapod/`. Removes manual human `decapod init`, interactive terminal setup wizard, and manual cloud login choreography from human onboarding paths while preserving Cargo (`cargo binstall decapod`, `cargo install decapod --locked`) and Nix (`nix profile install github:DecapodLabs/decapod`) alternatives and all technical CLI/agent reference pages (`docs/book/src/reference/{cli,propodus,cloud-projects}.md`).
- **Truthful, versioned embedded product field guide (`docs/agent/product-field-guide.md`, `decapod.product-field-guide.v1`)**: Compiles a factual, inspectable, reviewable product reference into the binary under `docs/agent/` (indexed in `docs/agent/{README.md,api-index.md,llms.txt}` and `.config/build/decapod.BUILD.bzl`) strictly separate from `assets/constitution.json` and `decapod constitution list`. Covers honest governance limits, Local vs. Darkmatter Pro shared-state boundaries without invented pricing or pressure, agent onboarding rules, and public empirical references (`omnigent-ai/omnigent/discussions/19237`, `DecapodLabs/decapod#2693`, `DecapodLabs/memoria#212`, `https://decapodlabs.ai/docs/decapod/`) separating cooperative behavior, detected bypass, independently enforced prevention, and unproven guarantees.
- **Read-only, zero-network `decapod onboarding` CLI (`src/decapod/core/onboarding.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/docs_cli.rs`)**: Exposes `decapod onboarding [--dir <PATH>] [--format text|json]` under `OperationClass::AnalyzeReadOnly` with zero filesystem mutations and zero network probes, classifying `initialized_resume` (never reinitialize existing governed clones) vs. `uninitialized_bootstrap`, flagging existing custom repository instruction files (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `.cursorrules`, `.github/copilot-instructions.md`) for preservation, and emitting only exact verified CLI commands.

## Observed Failure to Independently Verified Regression Fixture Qualification (#2696)

Qualifies Decapod's existing evaluation, incident-proposal, portable-observation, governed-transition, prompt-safety, and causal-graph machinery to turn observed agent failures into reproducible, independently verified regression fixtures without introducing a new eval service, daemon, prompt CMS, collector, scheduler, or slash-command workflow:

- **Proposal-only bounded scenario fixtures from redacted observations (`src/decapod/plugins/eval.rs::propose_regression_scenario_fixture`, `decapod qa eval propose-fixture`)**: Compiles authorized redacted observations/traces into bounded, content-addressed `decapod.eval-regression-fixture-proposal.v1` proposals (`proposal_only = true`, `auto_applied = false`, `grants_readiness = false`, `requires_governance_admission = true`) carrying bounded inputs, deterministic external-tool mocks, initial state, source/revision/intent/constraints, deterministic checks, partitioned required/optional cases, expected independently observable effects, exact applicable policy/compiler/test hashes, and explicit replay/fidelity limits while rejecting raw transcripts, hidden reasoning, secrets, private source copies, unfrozen holdouts, and weak or self-serving agent assertions.
- **Explicit replay honesty, case partitioning, advisory model graders, and exact-subject invalidation (`src/decapod/plugins/eval.rs`, `tests/regression_fixture_qualification_2696.rs`)**: Separates `deterministic_offline_replay` (requiring `mocked_deterministic` external state) from `nondeterministic_live_rerun`, `repeated_run`, and `unknown_external_state`; partitions cases into `regression`, `adversarial`, and repair-independent frozen `holdout` sets where required-case failures dominate unchanged aggregate scores; records versioned advisory model grader disagreements, `unknown` verdicts, and judge model/prompt sensitivity without ever minting independent proof or overriding deterministic failures; and enforces failing baseline plus passing candidate bound to exact `(repo, revision, subject_digest)` with fail-closed invalidation whenever input, test, policy, compiler, repo, revision, or subject digest changes.
- **Failure families and exact occurrence preservation (`src/decapod/plugins/eval.rs::group_failure_families`, `normalize_failure_signature`, `verify_failure_family_index`, coordinating `#2476`/`#2589` & Memoria authorized recall)**: Deterministically groups comparable redacted failure observations by verified predicate, applicable subject (`repo`, `obligation_id`, `scope`), and versioned normalized failure signature (`sig-norm.v1`/`sig-norm.v2`) strictly as a non-authoritative investigation index (`signature_role = "investigation_index_only"`, `common_root_cause_asserted = false`) while preserving independently distinct attempts, first/last observation timestamps, changed inputs, source/coverage metadata, classification correction history, identity conflicts, missing-identity uncertainty, and recurrence after independently verified repair without collecting raw transcripts, creating a clustering service, or allowing later successful unrelated calls to close earlier obligations.

## Detached Cryptographic Admission Receipt Verification & Offline Consumer Contract

Establishes Decapod's generic public detached cryptographic admission receipt verification interface for hosted `[repo] backend = "darkmatter"` repositories while keeping `[repo] backend = "local"` and `[repo] backend = "state"` 100% offline, free, and byte-unchanged:

- **Detached cryptographic admission receipts (`src/decapod/core/admission_receipt.rs`)**: Defines the deterministic `decapod.admission-receipt.v1` / `decapod.admission-receipt-envelope.v1` schemas, lexicographically sorted compact JSON canonicalization, domain-separated verification (`ring::signature` + `sha2` + `crypto_agility` `PqSignatureBackend` with zero new dependencies), release entrypoint fingerprint digesting (`compute_release_fingerprints_digest`), and out-of-worktree `0600` receipt custody (`.decapod/data/admission-receipts/<commit>.json`) that never alters Git commit hashes.
- **Zero new repository settings and fail-closed hosted assurance (`src/decapod/core/enterprise_auth.rs`, `src/decapod/core/project_specs.rs`, `src/decapod/core/cloud_proof.rs`, `src/decapod/core/validation_runtime.rs`)**: Preserves `[repo] backend = "darkmatter"` as the sole repository setting, surfaces optional non-secret runtime assurance identity (`EffectiveAssuranceConfig`) on `EffectiveConfigV1` and optional `assurance_*` public identity fields on `.decapod/managed/.manifest.json` (omitted in local/state modes), fails closed on revoked or suspended assurance keys with zero silent local fallback, and automatically fetches/persists/verifies detached receipts when `protection_state == "protected"`.
- **Pure offline verification CLI & forge-agnostic remote identity (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/repo_identity.rs`)**: Exposes `decapod verify-admission` for zero-network, compromised-forge-resilient offline verification against pinned trust roots and exact candidate/base/policy/manifest/release-fingerprint/checkpoint digests, and additively resolves non-GitHub HTTPS/SSH Git remotes (GitLab, Forgejo, Gitea, self-hosted Git) into deterministic `RepositoryIdentity` and `remote_identity_digest` bindings while preserving GitHub normalization unchanged.

## Independently Replayable Mutation Campaign, Cryptographic Conformance, Empirical Assurance Report & Editorial/Brand Doctrine (#2703, #2704)

Establishes revision-bound, independently replayable empirical assurance over Decapod's cryptographic primitives, core verification boundaries, and recurring engineering workflow classes while institutionalizing capability-first public editorial doctrine and the canonical Decapod Labs brand invariant:

- **Cryptographic reference-vector & entrypoint qualification (`tests/crypto_reference_vectors_2703.rs`, `#2703`)**: Verifies Decapod's pure-Rust NIST FIPS 202 SHA3-256 (`core::crypto_agility::sha3_256`, including exact 135/136/137-byte Keccak rate boundaries and 1,000,000-byte `'a'` input), RFC 8032 Section 7.1 Ed25519 vectors, RFC 7638 / RFC 8037 OKP JWK thumbprint, RFC 9449 DPoP + `decapod_req` integrity binding, constant-time `core::http_transport::verify_bearer_token`, and stale-fingerprint self-hosting vs stable-downstream entrypoint qualification (`core::entrypoint_integrity`).
- **Frozen-fixture mutation campaign, independent holdout replay & empirical assurance report (`tests/verification_contracts_2703.rs`, `tests/verification_qualification_2703/`, `docs/conformance/empirical-assurance-report-2704.md`, `#2703`, `#2704`)**: Reconciles existing fault-detection and conformance suites (`#1795`, `#1964`, `#2217`, `#2380`–`#2382`) without adding a competing verifier or mandatory lifecycle gate; executes a 15-case risk-ranked isolated mutation campaign (`12/12` bad-implementation contracts killed across `2/2` repeats, `1/1` weak verifier surfaced as `survived`, `2/2` known-good controls with `0` false kills, `8/8` independent frozen-holdout replay agreement) plus a 5-workflow-class comparative harness (`5/5` governed convergence vs `0/5` unguarded controls) and publishes machine-readable JSON receipts and a factual report pinning exact commit, binary, and toolchain provenance.
- **Editorial doctrine & mandatory brand invariant (`assets/constitution.json`, `README.md`, `docs/book/`, `assets/showcase/generated/`, `tests/constitution_doctrine_2400.rs`, `tests/doc_alignment.rs`)**: Institutionalizes capability-first public communication (`"Lead with the capability. Earn the technical conversation."`) and canonical Decapod Labs brand provenance (`logo-a.png` light, `logo-b.png` dark, official icons/mascot from `DecapodLabs/decapodlabs.github.io`, forbidding improvised or re-lettered marks) into existing constitution nodes (`methodology/PRODUCT`, `docs/README`, `core/DOCS`) while preserving the 241-node admission and schema invariants; fixes `docs/book/theme/index.hbs` dark-theme wordmark (`logo-c.png` -> `logo-b.png`), uplifts `README.md` and `docs/book/src/{index,introduction,quickstart}.md` to capability-first plain English with Homebrew-first installation (`brew install decapodlabs/tap/decapod`), `https://decapodlabs.ai/`, and current `v0.201.0` badge, and syncs visually verified brand-compliant showcase media.

## Public Marketplace Client, Plugin Author SDK, Continuation Contract, Optional Capability Discovery & Per-Repo Machine Registration (#2764, #2765, #2768, #2769, #2775, #2782)

Delivers Decapod's open-source extension authoring, offline simulation, inert interrupted-work continuation, outside-repo Marketplace installation, bounded optional capability discovery, and per-repository machine slot registration boundaries with zero weakening of `decapod validate` proof authority:

- **Explicit stage separation & fail-closed runtime admission (`src/decapod/core/extension_sdk.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/rpc.rs`, `#2764`)**: Separates `author_lint`, `conformance`, and `runtime_admission` (`decapod.marketplace-admission.v1`, `grants_readiness: false`), cross-checks requested targets against `WasmComponentWasip2` vs `ScrubbedStdioJsonRpc`, verifies host API compatibility, declared permission ceilings, revocation lists, monotonic `policy_epoch`, and dual pinned platform Ed25519 trust roots, and exposes `decapod ext admit` / `ext.admit` plus `ext.verify` artifact parity.
- **Public Plugin API schemas, Author SDK CLI, offline simulator & inert continuation contract (`assets/schemas/*.schema.json`, `src/decapod/core/plugin_sdk.rs`, `src/decapod/core/extension_sdk.rs`, `docs/book/src/reference/extensions.md`, `#2765`, `#2782`)**: Publishes Draft 2020-12 JSON schemas for `decapod.plugin.rpc.v1`, `decapod.extension-manifest.v1`, `decapod.plugin-release.v1`, `decapod.plugin-capabilities.v1`, `decapod.marketplace-admission.v1`, `decapod.continuation-observation.v1`, and `decapod.continuation-proposal.v1`; delivers `decapod ext init|lint|simulate|package` (supporting open-source and closed-source compiled binaries); preserves strict `PluginRpcRequest`/`PluginRpcResponse` `#[serde(deny_unknown_fields)]` and read-only `ALLOWED_PLUGIN_RPC_METHODS` while letting `observe_delta` propose strictly inert next-step/readback/wait/blocker/stop actions (`grants_readiness: false`, `side_effects_performed: 0`).
- **Outside-repo Marketplace client & verified binary installer (`src/decapod/core/marketplace.rs`, `#2768`)**: Delivers `decapod marketplace {search,inspect,login,library,restore,install,update,pin,status,rollback,remove,logout}` and matching `marketplace.*` RPC ops storing binaries strictly outside the source repository and outside `<project>.decapod` sidecars, with bounded non-executable staging, exact length + SHA-256 + dual-root admission verification before atomic promotion, rollback preserving prior admissible versions on corrupt/unauthorized updates, multi-device restore, and independent offline install receipt replay after removal.
- **Bounded optional capability discovery (`src/decapod/core/optional_capabilities.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/capability_contract.rs`, `src/decapod/core/discover.rs`, `#2769`)**: Surfaces opt-in, dismissible, string-sanitized, hard-capped optional capability hints (`installed`, `available`, `restorable`, `incompatible`, `unavailable`, `unknown`) strictly isolated from policy, proof, and validation verdicts and automatically suppressed in CI and headless/noninteractive environments.
- **Per-repository machine registration & cached signed offline lease (`src/decapod/core/host_identity.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/machine_lease.rs`, `#2775`)**: Promotes `os_current_host_id()` into shared `core::host_identity` deriving domain-separated SHA-256 `machine_id` (with persisted local fallback for containers), records host-debounced disjoint `refs/decapod/machines/<machine_id>` descriptors on sidecar writes, adds `decapod machines {status,list,retire}` CLI/RPC, verifies cached Ed25519 signed offline leases (`<project>.decapod/.local/lease.json`) and optional signed Site License bundles, sends strictly minimal 8-field authorization requests, and unconditionally preserves read-only CI validation and offline receipt replay even on `slot_limit_reached`.

## External-Review Readiness: Sponsorship, Docs Manifest Parity, Headless Onboarding & Extension/Multi-Agent Documentation (#2700, #2672)

Reconciles GitHub issues `#2700` and `#2672` alongside confirmed P1/P2 external-review runtime and documentation defects without modifying `.github/workflows/*.yml`, `.decapod/config.toml`, or adding new dependencies:

- **Sponsorship discoverability (`#2700`)**: Adds `DecapodLabs` ahead of `alexhraber` in `.github/FUNDING.yml` (preserving `ko_fi: decapodlabs`) and adds restrained, visible links to `https://github.com/sponsors/DecapodLabs` across `README.md`, `CONTRIBUTING.md`, `docs/book/src/index.md`, and `docs/book/src/contributing.md`.
- **Docs manifest parity (`#2672`)**: Registers `reference/nix.md` (`slug: "reference/nix"`) and `reference/extensions.md` (`slug: "reference/extensions"`) in both `docs/docs.json` and `docs/book/src/SUMMARY.md`, backed by a deterministic Rust test (`tests/docs_manifest_parity.rs`) enforcing exact 1:1 parity across `docs/docs.json`, `docs/book/src/SUMMARY.md`, and `docs/book/src/**/*.md`.
- **Headless onboarding fix (`src/decapod/onboarding.rs`)**: Ensures `onboarding::interactive` checks `!crate::core::headless::is_headless()` so `decapod init --headless` (or `DECAPOD_HEADLESS=1`) never blocks on interactive TTY prompts.
- **Documentation accuracy & walkthroughs**: Fixes broken anchor links in `CONTRIBUTING.md` (`README.md#get-started`) and `docs/book/src/reference/nix.md` (`CONTRIBUTING.md#nix-development-shell`), updates `README.md` (`backend = "darkmatter"`, `v0.200.0`, `https://decapodlabs.ai/docs/decapod/`), documents Homebrew installation (`brew install decapodlabs/tap/decapod`) alongside Cargo in `README.md` and `docs/book/src/quickstart.md`, reconciles stale `bazelisk` instructions out of `docs/book/src/contributing.md`, documents the provider-independent extension and zero-egress observation boundary (including external knowledge providers such as Exa) in `docs/book/src/reference/extensions.md`, and adds a reproducible two-agent (`claude` + `codex`) command walkthrough in `docs/book/src/workflows/multi-agent.md`.

## Multi-Channel Release Convergence Gates & Exact-Version Integrity-Verified CI Installer (#2675)

Prevents partial releases and downstream controller drift across crates.io, Cargo Binstall, GitHub Releases, Homebrew, Nix/Cachix, and GHCR:
- **Exact-version, SHA-256-verified consumer CI installer (`src/decapod/core/assets.rs::template_github_action`, `tests/init_ci_scaffolding.rs`):** Replaces floating unpinned `cargo binstall --no-confirm decapod` (and stale-cache-poisonable `hashFiles('AGENTS.md')` keys) with an installer that parses the exact `<!-- decapod-release: X.Y.Z -->` pin from `AGENTS.md`, caches strictly by exact semver, downloads and verifies the GitHub Release archive with `sha256sum --check --status` before extraction, and verifies `decapod system version` equals the declared pin before running validation.
- **Permanent 6-channel convergence & stale-binary gate (`assets/tools/verify_release_convergence.py`, `Cargo.toml [package.metadata.binstall]`, `tests/release_dependency_policy.rs`):** Adds `[package.metadata.binstall]` aligned with `dist-workspace.toml` targets and a standalone convergence verifier that fails closed on unpublished registry dependencies, native-vs-registry version divergence (`PARTIAL_RELEASE_NOT_CONVERGED`), Homebrew checksum mismatch, incomplete Nix/Cachix or GHCR multi-arch indices, stale shadowed local binaries, or `AGENTS.md` controller mismatches.

## `[repo] backend = "state"` Zero-SQLite Hardening, Sub-Millisecond Hot Frontier & Scale/Soak Qualification (#2647, #2648, #2649, #2650, #2652, #2660)

Closes the remaining SQLite leak surfaces across knowledge, ambient orientation, obligations, policy grants, and effective-grant evaluation under `[repo] backend = "state"` while keeping legacy `"local"` (SQLite) and `"darkmatter"` (hosted cloud) 100% preserved and empirically qualifying multi-agent concurrency, sub-5ms hot-frontier latency, linearizability, and >100K-event migration/rollback parity:

- **End-to-end zero-SQLite recall for external non-coding Memoria agents (`src/decapod/plugins/knowledge.rs`, `src/decapod/plugins/ambient_learning.rs`, `#2647`, `#2648`)**: Routes `resolve_applicable_lessons`, `load_feedback_counts_by_entry`, `decay_knowledge`, `record_temporal_metadata`, `revoke_knowledge_decision`, `add_attested_knowledge`, `add_attested_superseding_knowledge`, `log_retrieval_feedback_with_item_ratings`, `ensure_promotion_source_active`, `lookup_promotion_event`, and `resolve_ambient_knowledge` directly to `SidecarStateRepo` so external non-coding Memoria notes written to `<repo>.decapod` with zero project code checkout are immediately recalled live across `context.resolve`, `resolve_applicable_lessons`, and `decapod infer orientation` with zero `.decapod/data/decapod.db` creation and zero code-repo commits.
- **Zero-SQLite policy/obligation/grant boundaries & linearizable Plane 3 CAS (`src/decapod/plugins/policy.rs`, `src/decapod/core/obligation.rs`, `src/decapod/core/repository_profile.rs`, `src/decapod/core/effective_grant.rs`, `src/decapod/core/sidecar_state.rs`, `#2649`, `#2650`)**: Routes policy approvals, live revocations, single-use transition receipt CAS consumption, and effective-grant evaluation through `SidecarStateRepo` (`refs/decapod/policy/grants` + Plane 2 `ControlPlane` assurance stream), guards SQLite-only obligation paths fail-closed in `state` mode, serializes concurrent multi-worktree shared sidecar ref updates via daemonless per-ref kernel `flock`, and achieves `< 1 ms p95` hot-frontier reads across 250K sealed Glacier archives alongside 100-agent disjoint claims, 1,000 zero-leak task lifecycles, and >100,500-event crash-resumable migration + byte-identical rollback parity.

## Container-Validation Ergonomics, Ephemeral Snapshot Classification, Bounded Proof Timeouts, Cross-VM Lease Continuity & Deterministic Validate Output Normalization (#2677, #2678, #2679, #2686)

Eliminates four concrete validation workflow blockers while preserving Decapod's `INV-BOUNDED-VALIDATE` and fail-closed authoring custody boundaries:

- **Runtime-ephemeral classification for container store snapshots (`src/decapod/core/dirty_classification.rs`, `#2677`)**: Classifies `.decapod/backups/container-store.<suffix>` ephemeral container store snapshot paths created by `decapod workspace ensure --container` as `DirtyFileClass::RuntimeEphemeral` so in-container `decapod validate` never trips commit-often with `1 unclassified Decapod file(s)` while keeping unrelated `.decapod/backups/*` paths fail-closed (`DirtyFileClass::Unknown`).
- **Config-derived bounded `decapod validate` outer timeout floor (`src/decapod/lib.rs`, `#2678`)**: Derives the default outer validation timeout floor from configured `[proof.repository_contract.executions.*] timeout_seconds` plus fixed validation overhead (`120s`), clamped to `[120s, 3600s]` when `DECAPOD_VALIDATE_TIMEOUT_SECS` / `DECAPOD_VALIDATE_TIMEOUT_SECONDS` is unset, preserving `INV-BOUNDED-VALIDATE` while never prematurely terminating configured long-running proof commands (e.g., `600s` container `cargo test --locked` builds).
- **Container tmpfs `workspace-leases/` seeding & cross-VM worktree authoring binding continuity (`src/decapod/core/workspace.rs`, `src/decapod/core/authoring.rs`, `#2679`)**: Seeds `{store_root}/workspace-leases` (`0700`) inside the container's `--tmpfs` `.decapod/data` mount before copying `/tmp/decapod-store.db`, and resolves host-recorded `authoring_bindings` across host-to-Linux-VM device/inode/btime differences when running inside a container runtime by strictly matching `(repository_id, branch, git_dir_path)` alongside active `(task_id, agent_id, lease_generation)` custody so `decapod validate` works out-of-the-box without manual `decapod workspace attach` on every container run.
- **Deterministic `qa verify recover` validate output normalization (`src/decapod/plugins/verify.rs`, `#2686`)**: Normalizes ephemeral tokens (`ve_[0-9a-f]+` validation epoch IDs, `decapod-readiness-*` temp directories, `remaining task claim lease (\d+s)` countdowns, `duration_ms`/`elapsed_ms`, and `10-digit` epoch timestamps) in `normalize_validate_output` while preserving every semantic gate/check pass/fail line so consecutive identical passing runs do not falsely roll back with `"validate output hash changed"`.

## Automated Docs Site Dispatch Step-1 Admission and `v0.200.0` Docs Badge Sync

Keeps the published Decapod documentation portal (`https://decapodlabs.ai/docs/decapod/`) synchronized with `v0.200.0` and prepares the governed two-step transition for automated post-release docs dispatch without weakening `decapod.pr-readiness.v1` or `native-owner` secret boundaries:

- **Synchronized docs manifest (`docs/docs.json`)**: Updates the `docs/docs.json` version badge from `v0.197` to `v0.200.0` while verifying exact 1:1 chapter alignment with `docs/book/src/SUMMARY.md`.
- **Step-1 reviewed next-hop admission (`src/decapod/core/readiness_profile.rs`, `tests/fixtures/release_announce_docs_dispatch.patch`)**: Admits `DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST` (`sha256:a07fb206e0addf823069f4b7c4cf339962e1ef635cb0bb4c0bd08dfc6de1fe3b`) in `reviewed_next_hop_workflow_digests()` and `validate_release_workflow_pair()` and pins the exact Step-2 `.github/workflows/release.yml` patch fixture (`tests/fixtures/release_announce_docs_dispatch.patch`) so once released in `v0.201.0`, Step 2 can activate the `announce` `repository_dispatch` (`event_type=docs-updated`, `client_payload[product]=decapod`, `client_payload[tag]`) to `DecapodLabs/decapodlabs.github.io` under `needs.release-owner.outputs.native-owner == 'true'` while keeping the current `v0.200.0` workflow contract untouched in Step 1.

## Live Runtime Wiring for `[repo] backend = "state"` (`<repo>.decapod` Sidecar + Plane 4 `witnesses.db`) (#2647, #2649, #2650, #2652, #2660, #2675)

Completes end-to-end live runtime execution for `[repo] backend = "state"` across ordinary Decapod CLI, RPC, workspace, container, and validation workflows while keeping `[repo] backend = "local"` (legacy SQLite default) and `[repo] backend = "darkmatter"` (hosted cloud) 100% intact and untouched:

- **Zero-SQLite ordinary execution on `[repo] backend = "state"` (`src/decapod/core/state_runtime.rs`, `src/decapod/core/todo_state.rs`, `src/decapod/core/authoring.rs`, `src/decapod/plugins/knowledge.rs`)**: Every active `todo` command (`add`, `list`, `get`/`show`, `claim`, `claim-status`, `work-claim`, `renew`, `yield`, `release`, `done`, `archive`, `comment`, `edit`, `handoff`, `fleet`, `heartbeat`, `presence`, `categories`, `register-agent`, `ownerships`, `owners`, `expertise`, `delegate`, `worker-run`), `data knowledge` (`add`, `search`, `show`, `promote`) and `rpc` (`agent.init`, `context.resolve`, `todo.*`, `store.*`) routes directly to the adjacent `<parent>/<repo>.decapod` Git sidecar (Planes 2 & 3) and strictly isolated host-local `<data_root>/witnesses.db` (Plane 4), never creating or mutating `.decapod/data/decapod.db` and leaving frozen pre-cutover `decapod.db` files byte-for-byte identical after `decapod state migrate`.
- **Monotonic multi-agent coordination & remote CAS parity (`src/decapod/core/sidecar_state.rs`, `src/decapod/core/workspace.rs`, `src/decapod/plugins/container.rs`, `src/decapod/core/validate.rs`)**: Fixes `release_lease` lease-generation monotonicity by atomically persisting `lease_generation` into `refs/decapod/frontier/active` in the same multi-ref CAS as lease/resource deletion (`1 -> 2` on re-claim), adds best-effort remote fetch/push across control/governance/presence/writer refs, eliminates SQLite backup requirements for state-mode containers (bind-mounting `<repo>.decapod` directly), and wires `decapod validate` to verify sidecar manifest, frontier, provisional-lease absence, and Plane 4 worktree authoring custody while rejecting candidate downgrades from accepted `state` to `local`.

## Local container validation without database backup (#2592, #2641)

An agent validating a committed branch can continue when the repository denies database backup. Keep the existing task and its worktree. Use the local container runner with the exact commit and the existing coordination store. Never ask for a broader maintenance grant to finish this validation.

## Additive `[repo] backend = "state"` (`<repo>.decapod` Sidecar), Broker Bloat Elimination & Embedded `changelog_reader` (#2647, #2648, #2649, #2650, #2652, #2660)

Ships Decapod's Git-native adjacent `<repo>.decapod` state/knowledge/orchestration sidecar and embedded binary release-awareness as additive `v0.x` capabilities while keeping existing `"local"` (SQLite) and `"darkmatter"` (hosted cloud) repositories completely unbroken and holding any `v1.0.0` release tag:

- **Three-way first-class `[repo] backend` coexistence (`src/decapod/cli.rs`, `src/decapod/core/backend.rs`, `src/decapod/core/state_backend.rs`, `#2652`, `#2660`)**: Adds `[repo] backend = "state"` (alias `"sidecar"`) alongside `"local"` (default SQLite) and `"darkmatter"` (alias `"cloud"`), isolating mutable multi-agent operational state in a sibling Git repository (`<parent>/<repo>.decapod`, powered by `memoria-core v0.2.0` Glacier storage) and strictly host-local custody artifacts in `<data_root>/witnesses.db` (Plane 4) so product repositories retain immutable per-commit governance without operational churn.
- **Immediate `"local"` bloat relief & verified streaming migration (`src/decapod/core/broker.rs`, `src/decapod/core/pool.rs`, `src/decapod/core/witness_store.rs`, `src/decapod/core/state_migrate.rs`, `#2648`, `#2650`)**: Suppresses default SQLite `events(stream='broker')` writes on read-only and idempotent `*.init` schema-ensure operations (reclaiming 91.76% of historical broker rows on live 838.49 MiB `decapod.db` telemetry), lifts Plane 4 witnesses out of `request_dedupe`, and delivers crash-safe `decapod state migrate` / `verify` / `rollback` with SHA-256 verification and atomic `[repo].backend` switching (`838.49 MiB -> 32.33 MiB`, 25.93x reduction, 244.9 MB peak RSS, 36/36 tables verified).
- **Offline-capable embedded `changelog_reader` & `crates.io` update awareness (`assets/build/compress_constitution.rs`, `src/decapod/core/assets.rs`, `src/decapod/core/docs_cli.rs`, `src/decapod/lib.rs`, `docs/trust-and-egress-inventory.md`)**: Compresses recent `CHANGELOG.md` releases into the binary at build time, exposes `decapod docs changelog [--limit N] [--since VER] [--check-update] [--format json|text]`, and wires `changelog_reader` into `AGENTS.md` and generated agent entrypoints so agents surface newer `crates.io` versions, deprecations, sunset warnings, and opt-in config migrations without breaking offline execution.

## Measured tool lookup in shared installations (#2645)

Let repository proofs use a shared system or package manager installation without requiring an operator to curate a directory or change accepted policy. Child lookup must stay within the reviewed program and declared toolchain.

## Recovery Checkpoint Container Coverage and Daemonless Pushed-Work Recovery (#2611, #2616)

Eliminates two concrete recovery-path blockers while preserving Decapod's daemonless, local-first, fail-closed authority boundaries:

- **Allowlist-scoped recovery checkpoint container coverage (`src/decapod/core/container_custody_proof.rs`, `#2611`)**: Distinguishes permitted allowlisted containers from explicitly required containers during recovery-checkpoint mount validation so a single running allowlisted container (e.g., an active recovery container while stopped homelab services such as `sonarr`, `transmission`, or `tang` are absent) succeeds with `PartialAllowlistCoverageVerified` and transparent `absent_optional_allowlisted_containers` reporting instead of falsely failing with `"Expected containers not found"`, while keeping unallowlisted running containers, mount escapes/traversals, missing required containers, empty allowlists, and zero running allowlisted containers strictly fail-closed.
- **Duplicate-free daemonless pushed-work recovery (`src/decapod/core/pushed_work_recovery.rs`, `#2616`)**: Reconciles live task claims, remote branch heads, accepted base, open and merged PRs, and publication receipts at handoff or recovery without a daemon, human-maintained queue, or authority bypass. Classifies deliveries distinctly as `Unpublished`, `AlreadyRepresented`, `Superseded`, `Blocked`, or `IndependentlyActionable`, compares exact content across full and substantive change sets (including governance artifacts and differing bases), never infers readiness from a push banner, never lets patch similarity authorize merging/closing/deleting branches, respects active owners and signed history, and resumes authorized publications idempotently with live head/base/PR recheck while isolating single failed gates to their affected delivery.

## Repository Knowledge Migration to Memoria, Ambient Learning Parity & Outcome Measurement (#2608, #2609, #2610)

Migrates repository-scoped knowledge persistence behind existing Decapod entry points while keeping governance, intent, custody, proof, publication, and unrelated SQLite state strictly in Decapod, preserving ambient learning parity without new routine commands, and adding versioned controlled outcome measurement:

- **Memoria-compatible repository knowledge migration with verified rollback (`src/decapod/plugins/memoria_bridge.rs`, `docs/migration/knowledge_memoria_2608_inventory.md`, `#2608`)**: Publishes the source-grounded compatibility inventory mapping `src/decapod/plugins/knowledge.rs` and `#657`, `#2023`, `#2040`, `#2045`, `#2051`, `#2401`, `#2493`, and `#2557` to executable parity checks; embeds a standalone acyclic Memoria-format engine preserving 256-byte core datagram wire compatibility (`MEMO`, v1, SHA-256 checksummed) plus SHA-256-verified auxiliary attachment records for lossless long content, scopes, attestations, timestamps, TTL, revocations, supersessions, conflicts, feedback, promotions, and recipes; binds Git worktrees to their canonical repository while isolating forks and refusing ambient `~/.memoria` access; enforces one authoritative writer per migration stage with idempotent snapshot/migrate, shadow-read equivalence gating, and verified rollback that preserves post-cutover writes without resurrecting revoked entries.
- **Ambient learning parity across agents, corrections & handoffs (`src/decapod/plugins/ambient_learning.rs`, `#2609`)**: Resolves bounded task context across `intake`, `handoff`, `compaction`, and `material_change` preferring authoritative project evidence, treating retrieved text strictly as non-authoritative data, withholding restricted scopes while allowing independent work, and explaining selection/omission/uncertainty on demand; captures corrections, preferences, discoveries, failure conditions, unsuccessful attempts, and verified remedies within owner policy with concurrent observation deduplication; detects repeated questions, missed guidance, and missing evidence; suggests reconsideration when conditions change without automatic invalidation; binds promotion approvals to exact content SHA-256, scope, policy version, and freshness window; and provides cross-host diagnosis and byte-exact reversible repair while preserving custom instructions and reporting unavailable hosts honestly.
- **Versioned outcome measurement & matched isolated trials (`src/decapod/plugins/knowledge_outcome.rs`, `#2610`)**: Records minimal versioned outcome observations separately from knowledge bodies distinguishing `discovered`, `retrieved`, `considered`, `applied`, `verified`, `evaluated`, and `unknown`; deduplicates retries via `idempotency_key`; refuses success credit from retrieval or self-report alone; separates trimmed bytes, actual tokens, measured savings, and estimates alongside Wilson 95% confidence intervals, denominators, failures, and abstentions; enforces constant-condition matched isolated trials across `agent_alone`, `governance_without_recall`, `applicable_recall`, `selective_withholding`, and `stale_conflicting_synthetic_control` while blocking misleading controls from live work; guarantees utility never mutates truth or authority; and exercises `#2608` before and after migration.

## Repository-Level Agent Harness & Model Routing Preferences (`[agent.routing]`, #2567)

Allows repository maintainers to declare optional default primary, secondary, and tertiary agent harness and model routes in `.decapod/config.toml` under `[agent.routing]` while preserving local user overrides in Darkmatter UI or inline in prompts (e.g. `"with antigravity"`):

- **Sensible zero-breakage defaults (`src/decapod/cli.rs`)**: Omitting `[agent]` or `[agent.routing]` remains completely valid with zero warnings and defaults to `orchestrator_policy = "primary_first"` so Darkmatter/Amnion/Pincher route prompts straight to the repo's primary orchestrator agent instead of relying on brittle heuristics, while `"explicit_only"` supports explicit per-prompt or local UI selection.
- **Extensible strict schema validation (`src/decapod/cli.rs`, `src/decapod/core/validate.rs`)**: Validates `orchestrator_policy` (`"primary_first"` | `"explicit_only"`), optional `primary`/`secondary`/`tertiary` `AgentRouteTarget` slots with non-empty lowercase ASCII slug `harness` (`[a-z0-9._-]+`, covering canonical harnesses `antigravity`, `claude`, `codex`, and `pincher` plus future custom slugs) and optional non-empty trimmed `model`, rejecting invalid values or unknown keys fail-closed with actionable `INVALID_CONFIG_SCHEMA` diagnostics.

## Darkmatter Tagline Rollout (`decapodlabs.github.io#259`)

Aligns Decapod's user-facing documentation landing surface (`docs/book/src/index.md` and `docs/book/src/custom.css`) with the canonical Darkmatter tagline cataloged in `DecapodLabs/decapodlabs.github.io#259`:

- **Two-line product lockup & exact copy**: Sets the Darkmatter offering card heading in `docs/book/src/index.md` to two lines (`Darkmatter` / `Know your software.`, preserving sentence case and trailing period) with dedicated `.decapod-offering-tagline` typography in `docs/book/src/custom.css`.
- **Actionable web CTA**: Pairs the tagline with the concrete action `Explore a codebase in Darkmatter` linking to `https://decapodlabs.ai/darkmatter/` without modifying Decapod CLI, RPC, or runtime semantics.

## Autonomous Cross-Agent Historical Reconciliation for Merged Done Unowned Sibling TODOs (#2574)

Eliminates the multi-agent deadlock where an already-`done`, merged, unowned (`assigned_to` empty) sibling TODO lacking its final `verification_proof` receipt blocks every other `basic`-trust agent in the same repository from completing `decapod validate` without spoofing another agent's `DECAPOD_AGENT_ID` or forcing a human to run manual CLI remediation:

- **Strict active-custody preservation (`src/decapod/plugins/verify.rs`)**: Keeps `VALIDATION_HISTORY_OWNER_MISMATCH` enforced unconditionally whenever a task is `open`, `in_progress`, or actively owned (`assigned_to` non-empty) so no agent can hijack or close another agent's active task.
- **Safe cross-agent historical reconciliation (`historical_completion_actor_allowed`)**: Permits a `basic`-trust agent acting under its own identity to reconcile historical completion (`decapod todo done --id <id> --validated --commit <sha>`) strictly when `target.status == "done"` and `target.assigned_to` is empty/absent, while continuing to enforce immutable task-journal replay (`task_journal::check_validation_binding`), candidate integration into `origin/<base>` (`proof.verify_integration`), and zero contract drift.

## CI `musl-publication` 40-Minute Timeout Step-2 Activation (#2487)

Activates the Step-2 workflow transition admitted by `decapod v0.196.0` (`MUSL_TIMEOUT_WORKFLOW_DIGEST` in `src/decapod/core/readiness_profile.rs`):

- **Eliminate 20-minute `musl-publication` cancellations (`.github/workflows/ci.yml`, `.decapod/config.toml`)**: Applies `tests/fixtures/ci_musl_timeout_2487.patch` to raise `musl-publication` `timeout-minutes` from `20` to `40` on both `x86_64-unknown-linux-musl` (native) and `aarch64-unknown-linux-musl` (QEMU user-mode) and reconciles `proof.required_profile.reviewed_sources_digest` to `sha256:521f5846f263ab73eda76498b58d4c48ad06838035a2a7d31f2df9619435bf83`, preserving every required check, matrix member, trigger, and attempt-scoped custody upload identically.

## Pre-Commit Working-State Evidence Applicability and Cross-Session Operation Identity (#2526)

Qualifies and hardens Decapod's existing pre-commit working-state observation, completion-evidence, and mediated action-reconciliation contracts without introducing a second runtime, host hook, or parallel evidence store:

- **Pre-commit working-state applicability at unchanged `HEAD` (`src/decapod/core/completion_evidence.rs`, `src/decapod/core/observability_projections/`)**: Distinguishes staged index blobs from unstaged working-tree bytes (`WorkingTreeEntry.{git_status, index_sha256}`) and eliminates leading-space truncation on unstaged `git status --porcelain` lines so relevant edits, staged-vs-unstaged (`MM`) splits, partial observations, and changed check requirements immediately withhold current completion credit while fresh independent verification of the updated state succeeds cleanly.
- **Cross-session operation identity and reconciliation before retry (`src/decapod/core/action_admission.rs`, `tests/working_state_evidence_applicability_2526.rs`)**: Verifies that an admitted mediated operation executed before an uncertain acknowledgment preserves operation, scope, custody, and observed effect identity across independent sessions; refuses replay, wrong-session, late previous-attempt, revoked/expired custody, and wrong-scope claims; and keeps cooperative adapters explicitly distinct from independently enforced boundaries.
- **Historical validity vs current applicability controls**: Verifies identical committed candidates with differing check histories, false-success tampering, failed or zero-assertion checks, and changed test dependencies or evaluation criteria so historical receipts remain preserved without granting current applicability.

## Bounded Shared Context and Complementary Task Claims Under Contention (#2523)

Qualifies Decapod's task-claim conflict recovery, bounded knowledge retrieval, dependency-bound proof evaluation, and joint invariant validation contracts together under deterministic multi-agent contention without introducing a scheduler or replacement harness:

- **Actionable complementary work on claim conflicts (`src/decapod/core/todo.rs`)**: Exclusive task and enforced shared-resource claim conflicts preserve first-come-first-served incumbent custody and `#2048` structured remediation while surfacing bounded, read-only, non-reservation `complementary_candidates` (scanning up to 32 open unclaimed tasks with satisfied dependencies and zero enforced resource collisions) so contending agents converge on disjoint complementary slices within bounded retries without lock starvation.
- **Anti-crowding bounded shared context (`src/decapod/plugins/knowledge.rs`)**: Prioritizes distinct guidance bodies ahead of repetitious copies under output budgets, tags repetitious copies explicitly (`repetitious_guidance_deprioritized`), preserves conflicts and unresolved prerequisites, distinguishes budget truncation from negative evidence, and handles contribution revocation, reordered insertion, and late corrections deterministically.
- **Dependency-bound proof credit & shared-invariant qualification (`src/decapod/core/obligation_ledger.rs`, `src/decapod/core/trajectory.rs`, `tests/coordination_contention_conformance_2523.rs`)**: Withholds current proof credit identically across input permutations when dependency coverage is missing, conflicting, or subject to a cross-obligation open blocking defect; preserves distinct same-ID trajectory records; and proves that two locally passing effects violating a shared invariant keep the composed candidate unqualified.

## Path-Scoped Guidance Conformance Through Edits and Context Renewal (#2522)

Qualifies and hardens Decapod's existing scoped knowledge, convention, and orientation surfaces without introducing a duplicate skill store, host-specific format, automatic skill trust, or arbitrary repository script execution:

- **Canonical normalized path resolution (`src/decapod/plugins/knowledge.rs`, `src/decapod/plugins/aptitude.rs`, `src/decapod/core/docs.rs`)**: Normalizes reads, proposed modifications, renames, observed modifications, nested working directories, and linked worktree paths onto strict `/` path boundaries while explicitly disclosing traversal attempts, symlink escapes, ambiguous globs, invalid paths, and path-budget overflow as omitted/unknown coverage (`excluded`).
- **Overlapping conflict & adoption boundaries**: Surfaces contradictory guidance across overlapping applicable scopes sharing a `merge_key` and computes lesson conflicts prior to capsule budget truncation alongside `#2493` unified feedback attribution, while preventing repeated paths, duplicate/unattributed feedback, or prior summaries from inflating evidence or establishing adoption without explicit authorization.
- **Context renewal & affected-only recheck (`tests/path_scoped_guidance_conformance_2522.rs`)**: Verifies interruption and independent-session renewal after a failed check via released CLI/RPC interfaces (`todo get`, `infer orientation`, `context.resolve`, `govern trajectory status`) and confirms newly applicable rule versions at unchanged source revisions recheck only affected obligations while preserving historical receipts.

## Strict-Proof First-Party Cloud Account Operations and Cold-Start Device Enrollment (#2499)

Unblocks `decapod cloud login` and human-bearer Cloud account operations (`projects`, `status --live`, `devices --live`, admin commands, `connect_control`, `connect_existing_read_only`, `request_mfa_step_up`, and `revoke`) against first-party strict-proof origins (`https://api.decapodlabs.ai`) after `dactyl-db 0.29.0` enabled `requires_request_proof() == true` on all `AccountOperation` requests:

- **Eliminate local `device_proof_required` deadlock without downgrading strict proof (`src/decapod/core/cloud_client.rs`)**: Attaches an active scoped DPoP `RequestProofSigner` (`ContainerBrokerDpopSigner`, enrolled `DeviceKeyStore` key, or ephemeral in-memory Ed25519 key prior to device enrollment) to every strict-proof human-bearer `AccountOperation` call site so Dactyl preflight succeeds while keeping strict request-proof enforcement intact.
- **Prevent premature unenrolled key persistence and false session invalidation**: Keeps `DeviceKeyStore` free of unenrolled keys until `AccountOperation::DeviceEnroll` actually succeeds, treats `connector.requires_request_proof()` as strict DPoP in `resolve_operational_session` (preventing `DECAPOD_CLOUD_AUTH_SCHEME=bearer` downgrade and ensuring `404 device_key_not_found` re-enrolls instead of falling back to bearer-only), and maps `device_proof_required` to `CloudAuthStatus::KeyLost` (`dpop_proof_required`) so local signer preflight failures never wipe a valid saved human session via `persist_restart`.

## Enterprise Workforce & Non-Human Agent Authentication and Read-Only Effective Config (#2483)

Provides vendor-neutral enterprise workforce and non-human agent authentication (`decapod auth`) alongside a thin, strictly read-only effective runtime configuration view (`decapod config effective`) so operators and coding agents running Decapod gain cryptographic principal identity, instant revocation enforcement, and visibility into active repository and backend policy without turning Decapod into an administrative console:

- **Cryptographic workforce & workload identity (`src/decapod/core/enterprise_auth.rs`, `decapod auth`)**: Supports human workforce authentication (OIDC/SAML PKCE and device flows) and short-lived non-human agent/workload credentials (OIDC/SPIFFE/X.509 bound with RFC 9449 Ed25519 DPoP proof-of-possession), strictly enforcing `zero_static_keys = true` and rejecting static long-lived API keys (`AUTH_STATIC_KEY_FORBIDDEN`).
- **AAL2 step-up & fail-closed revocation custody**: Provides bounded AAL1-to-AAL2 step-up elevation (`decapod auth step-up`), fail-closed principal and delegating-human/SCIM revocation epoch verification (`decapod auth verify-revocation`, rejecting advanced epochs with `AUTH_PRINCIPAL_REVOKED` and immediately invalidating local custody), and mode-`0600` outside-repository session storage.
- **Strictly read-only effective configuration (`decapod config effective`, RPC `config.effective`)**: Merges local `.decapod/config.toml` with optional authenticated remote effective-policy snapshots into a single non-secret `decapod.effective-config.v1` envelope reporting backend mode (`local | remote`), principal role/AAL, delivery policy mode (`observe_only | operator_governed_execute | autonomous_hook_delivery`), egress/PII guard posture, non-secret `decapod.secret.ref.v1` slot names only, and explicit `observed | unobserved | unavailable` honesty without exposing administrative org/billing/IdP mutations.
- **Offline local-first preservation**: Local-mode repositories continue operating with zero account requirement, zero network egress, and physical zero-write invariance across read-only `auth status`, `auth whoami`, and `config effective` CLI and RPC surfaces.

## Repository-Owned Memoria Project Knowledge, Ambient Learning, Epistemic Authority & Per-Item Attribution (#2622, #2623, #2624, #2625, #2626, #2627)

Replaces legacy project knowledge persistence (`decapod.db:knowledge` and `#2608` `<data_root>/memoria_knowledge`) with repository-owned Memoria under `<repository-root>/.decapod/memoria/` and removes redundant binary-log, host-file repair, and synthetic telemetry machinery under *Let the Agent Work*:

- **Repository-owned canonical store & Git portability (`#2622`, `#2624`)**: Binds project knowledge strictly to `<repository-root>/.decapod/memoria/` (resolved from nested directories and linked worktrees with portable `git-root:<oid>` repository identity, rejecting path escapes, symlinks, nested `.git`, and ambient `~/.memoria` fallback). Tracks canonical per-entry JSON, immutable events, revocations, and `manifest.json` in project Git history while gitignoring `.decapod/memoria/.local*` and `*.lock`; supports offline index rebuild and deterministic 3-way semantic branch reconciliation that preserves conflicts and prevents stale branches from reactivating revoked advice.
- **Standalone `memoria` (`memoria-ai`) CLI interop, predecessor migration & rollback (`#2623`)**: Replaces duplicate 256-byte binary datagram encoding with a thin `MemoriaCliAdapter` that verifies an installed outside-checkout `memoria` executable (`version == 2`, `max_datagram_bytes == 256`), syncs public records to project-local `refs/heads/memoria/decapod-project`, and reads external permitted advisory facts into `resolve_context`. Migrates from both legacy SQLite and `#2608` binary bridges with crash-boundary recovery, restricted-data isolation, parity verification, single-writer cutover, and rollback preserving post-cutover writes and revocations.
- **Ambient orientation/claim wiring, 8 epistemic classes, 4 temporal axes & per-item attribution (`#2625`, `#2626`, `#2627`)**: Wires bounded `.decapod/memoria/` resolution into `OrientationPacket.knowledge` and `todo.rs::build_task_context`, enforces pre-ranking authorization/scope filtering (zero hidden ID leaks) -> 4-axis temporal/expiry/revocation -> relevance/reconsideration/cycle-bounded dependency evaluation -> pre-truncation conflict detection -> order-invariant tiny-budget packing/abstention, wires exact-bound promotion into `decapod data knowledge promote`, preserves authored user prose in generated entrypoints via `<!-- decapod-user-authored-start --> ... <!-- decapod-user-authored-end -->`, and records 7-stage per-item observations directly in `.decapod/memoria/events/` with matched-commit 3-arm replay evaluation.

## Historical source and work-claim observations

A source trace must distinguish a declaration in the selected tree from evidence
about the edit. Only commits touching the exact selected path count as contributions,
even when that path resembles a pattern and a sibling contains identical bytes.
Consumers can also ask which lease and which
verification results were actually observed on a work claim. Neither read
authorizes execution or grants publication readiness. A successful project
prerequisite run must name only the check that ran. It cannot stand in for
the separate validation of a publication candidate.

## Bound MCP schema discovery (#2033)

A host may request only the known tool schemas relevant to its current task.
Ordinary callers still receive the full registry, with a byte limit on each
response page. Discovery never changes whether the caller may invoke a tool.

## Physically Read-Only Observability RPCs and Zero-Write SQLite WAL Snapshots (#2247)

Ensures every allowlisted `observe.*` RPC (`observe.specs`, `observe.timeline`, `observe.workspace`, `observe.validation_plan`, `observe.pr_manifest`, `observe.context_provenance`, `observe.telemetry`, `observe.supervisory`) over CLI `--op`, `--stdin`, HTTP, or in-process library dispatch matches `decapod observe` by leaving every non-Git repository file and SQLite sidecar (`decapod.db`, `decapod.db-wal`, `decapod.db-shm`, `decapod.db.lock`, `migrations/catalog.json`, `version_counter.json`, `traces.jsonl`) 100% byte-identical and creating zero files when `.decapod/data` is absent:

- **Bypass Local startup & RPC trace appends (`src/decapod/lib.rs`)**: Routes allowlisted non-HTTP `Command::Rpc` `observe.*` requests directly to `run_rpc_command` after read-only `load_project_config_if_present` validation (bypassing `ensure_storage_dir`, startup migrations, worktree pruning, and agent presence clock-in) and guards both success and error `trace::append_trace` calls so neither normal nor refused observation RPCs create or append `.decapod/data/traces.jsonl`.
- **Physically zero-write live-WAL SQLite snapshot reads (`src/decapod/core/storage_lock.rs`, `src/decapod/core/db.rs`, `src/decapod/core/observability_projections/snapshot.rs`, `src/decapod/core/projection_budget.rs`, `src/decapod/core/telemetry.rs`)**: Eliminates SQLite WAL reader-mark mutations at `decapod.db-shm` offset 104 and `.lock` sidecar creation by acquiring an optional `O_RDONLY` shared lock only when `decapod.db.lock` already exists, copying `decapod.db` plus any active `-wal`/`-journal` sidecars into a private temporary directory, replaying/checkpointing only the temporary copy, and opening the snapshot through Dactyl's `AccessMode::ReadOnly` + `PRAGMA query_only = ON`. Live uncheckpointed WAL events remain visible while every repository file stays byte-identical.

## Dactyl v0.26.0 Consumer Qualification and Portable `#166`/`#168` Error Handling (`#2277` Phase 3)

Upgrades Decapod's pinned storage transport to `dactyl-db = "=0.26.0"` (crates.io SHA-256 `bf43a70ee9500fc9e34e8883fbf161bb525bbb9b07539a60f3a8fa71de8615ac`) and qualifies the `#166`/`#168` relation, cursor, snapshot, and reference consumer contract end-to-end through Decapod's real CLI and RPC surfaces (`decapod todo`, `decapod data federation`, `decapod observe supervisory`, `decapod rpc`):

- **Coherent read-only snapshot parity**: Consumes `dactyl-db 0.26.0`'s SQLite `BEGIN DEFERRED` + `ReadSnapshotGuard` wrapping on read-only `Connection::atomic()` batches via `DactylBridge::open_local(..., AccessMode::ReadOnly)` so multi-statement local reads never observe torn state across concurrent paired Decapod mutations.
- **Typed portable `#166`/`#168` transport refusals**: Maps all 12 portable Cloud capability, cursor, snapshot, generation, and reference error codes (`capability_unsupported`, `stale_cursor`, `cursor_expired`, `cursor_version_mismatch`, `cursor_scope_mismatch`, `snapshot_changed`, `snapshot_stale`, `generation_mismatch`, `reference_not_found`, `reference_redacted`, `reference_expired`, `reference_digest_mismatch`) plus `receipt_cursor_mismatch` cleanly across `CloudAuthErrorCode`, `cloud_client::diagnostic_for_status_code`, `cloud_proof::map_dactyl_control_error`, `rpc::classify_failure`, and `lib.rs::classify_decapod_error_for_rpc` with zero raw SQL/HTTP workaround advice and zero silent fallback to local SQLite.
- **Honest verification boundary**: Explicitly separates verified Local Decapod CLI/RPC consumer execution and deterministic transport refusal proofs (`tests/dactyl_consumer_qualification_166_168.rs`) from live hosted Decapod Cloud / Propodus remote `/batch`, cursor, snapshot, and reference round-trips, which remain pending live hosted deployment.

## Cooperative Single-Candidate Wall-Clock Budgeting for Daemonless Workspace GC (#2281)

Extends `#2034` and `#2168`'s bounded daemonless workspace garbage collector so a single expensive candidate (such as a standalone clone with hundreds of inherited tags, slow forge merge verification, or a large directory tree) cannot silently overrun `max_wall_clock` and report `budget_exhausted = false`:
- **One shared planning deadline across all phases (`src/decapod/core/workspace_gc.rs`, `src/decapod/core/workspace_storage.rs`, `src/decapod/core/workspace.rs`)**: Carries one `Instant` deadline from entry through forge lookup, Git ref/merge/uniqueness checks, legacy backfill scans, and recursive directory byte accounting (`measure_directory_bytes_until`, `find_ignored_nonreproducible_assets_until`). Any candidate whose planning crosses the deadline is deferred intact with zero partial byte totals, zero premature skips or ledger transitions, `budget_exhausted = true`, and truthful `remaining_candidates` (including with a single candidate).
- **Batched canonical ref comparison without weakening uniqueness protection**: Loads canonical repository refs once per GC pass via `git --no-replace-objects for-each-ref` and checks exact `(refname, objectname)` matches before falling back to per-ref ancestry checks, preserving every unique branch, annotated tag, custom ref namespace, reflog-only commit, and ignored non-reproducible asset while eliminating redundant per-ref subprocess storms.
- **Safe retry and honest boundary reporting**: Deferred candidates remain recoverable on subsequent passes without mutating disk or ledger state; cooperative traversal checks the deadline between entries while acknowledging that an individual blocking filesystem call or already-admitted cleanup effect may still run past the planning deadline and will still set `budget_exhausted = true`.

## Surface Proof Evidence-Persistence Failures and Reconcile Executed Checks Durably (#2196)

Separates a proof command's execution outcome from durable evidence acceptance so an observation never silently disappears or leaves an older passing observation authoritative when a newer required result failed to record:

- **Distinct execution verdict vs durable evidence acceptance (`src/decapod/core/proof.rs`, `src/decapod/plugins/health.rs`)**: `run_proofs` and `decapod govern proof run` never swallow claim-sync or health-observation write errors. Claim synchronization (`health::ensure_claim`) distinguishes expected idempotent duplicates from mismatched claim identity/kind/provenance (`PROOF_CLAIM_CONFLICT`), invalid claims (`PROOF_CLAIM_INVALID`), policy/scope denials, and storage/IO failures. Health persistence failures preserve the independent execution verdict (`passed` / `exit_code`) alongside the durable `verification` journal `event_id` and return typed `PROOF_OBSERVATION_UNRECORDED` rather than misrepresenting a persistence failure as an executed test failure or a verified pass.
- **No stale-pass survival & durable idempotent reconciliation without rerunning commands (`src/decapod/core/proof.rs`, `src/decapod/plugins/health.rs`, `src/decapod/core/events.rs`, `src/decapod/core/observability_projections/supervisory.rs`)**: Health derivation (`derive_claim_health_from_connection`, `inspect_claim`, `get_autonomy_at`), obligation verification (`obligation::derive_obligation_status`, `validate_obligations`), and supervisory projections cross-check canonical `events` (`stream = "verification"`, `event_type = "proof.executed"`) against `proof_events`; any unreconciled execution invalidates stale prior passes (`ASSERTED` + `PROOF_OBSERVATION_UNRECORDED`) until durably reconciled via `decapod govern proof reconcile` using the exact original `operation_id`, timestamp, actor, candidate commit, and proof definition digest with independent readback and zero command re-execution.
- **Cloud fail-closed parity & non-blocking ancillary cache boundary (`src/decapod/core/proof.rs`, `src/decapod/plugins/health.rs`, `src/decapod/core/cloud_proof.rs`)**: Cloud repositories fail closed with `CLOUD_BACKEND_UNAVAILABLE` on local proof/health SQLite paths without fallback, while hosted Cloud proof capture preserves read-only `get_operation` reconciliation on ambiguous post-send `outcome_unknown`. Failures in the non-authoritative `health_cache` projection surface `HEALTH_CACHE_PROJECTION_DEGRADED` truthfully without failing authoritative health reads or blocking unrelated verified obligation completion.

## Bounded Evidence Reference Resolution Through Governed Interfaces (#2127)

Allows governed tasks, agents, and verifiers to list compact scoped evidence handles and resolve bounded logical resource references (`kind`, `subject_id`, canonical `repo_id`/`scope`, optional immutable `revision` or `content_digest`) instead of repeating full payloads in context — without introducing a new artifact store, background process, or direct storage access by agents:

- **Guardrail invariant (`src/decapod/core/observability_projections/evidence_ref.rs`)**: Every handle, resolution, and top-level `EvidenceRefProjection` sets `read_only = true`, `authoritative = false`, `reference_is_not_authority = true`, `reference_is_not_proof = true`, and `response_digest_is_not_proof = true`. A dereferenceable ID, handle listing, or content digest never grants access authority or satisfies current proof on its own.
- **Logical kind isolation & fail-closed outcomes**: Resolves ten logical record kinds (`historical_revision`, `governance_claim`, `validation_receipt`, `source_anchor`, `claim`, `proof_event`, `decision`, `knowledge`, `federation_node`, `task`) strictly within their own canonical tables/sources so equal IDs across kinds or tenants never collide. Emits explicit typed outcomes (`resolved`, `denied`, `stale`, `superseded`, `partial`, `unavailable`, `unsupported`) on scope/tenant mismatch, revoked or missing authority, secret-sensitive or direct-storage paths, forbidden purposes, TTL expiry, record supersession, budget truncation, absent history, or unsupported transports/URIs (`cloud_support = "specified_pending_hosted_parity"`).
- **Historical accepted-source inspection without an active worktree**: Qualifies bounded inspection of an accepted default-branch Git revision and its historical `.decapod/governance.json` / `.decapod/managed/.manifest.json`, preserving exact `commit_sha`, `tree_sha`, predecessors, shallow-clone state, `governance_unchanged_from_predecessor`, rewritten-ref detection (`REWRITTEN_REF_DETECTED`), and the distinction between an accessible historical integration (`historical_accepted_integration`) and current candidate proof.

## Indexed and Bounded Canonical Proof-History Evaluation (#2195)

Keeps canonical proof-derived health correct and affordable as claims and `proof_events` histories grow, without weakening canonical proof semantics, introducing a duplicate evidence ledger, or granting authority to advisory `health_cache` entries:

- **Canonical `proof_events(claim_id)` index & schema conformance (`src/decapod/core/schemas.rs`, `src/decapod/core/migration.rs`, `docs/datastore-v2/logical_contract_v1.json`)**: Adds the minimum justified canonical index `idx_proof_events_claim_id` on `proof_events(claim_id)` across fresh bootstrap (`initialize_health_db`, `record_observed_proof_for_actor`, `initialize_single_datastore_schema`) and transactional, idempotent migration `health.proof_events.claim_index.v001` (sequence `1400`, validating exact non-unique binary `claim_id` key metadata and failing closed with `HEALTH_PROOF_INDEX_INVALID` on wrong-key indexes without disturbing retained evidence). Reconciles `docs/datastore-v2/logical_contract_v1.json` and canonical `inventory_digest`; hosted PostgreSQL/Dactyl parity remains separately coordinated outside the Local SQLite store.
- **Single-pass streaming & non-N+1 reduction (`src/decapod/core/dactyl_db.rs`, `src/decapod/plugins/health.rs`)**: Introduces `Statement::try_for_each_row` and single-pass `ProofHistory` reduction across `derive_claim_health_from_connection`, `get_all_health` (2 queries total instead of N+1), `get_autonomy_at`, and read-only `SnapshotReader::visit` inspection (`inspect_claim`, `list_health_bounded`), eliminating full-history `Vec<ProofEvent>` materialization and SQLite temp B-tree sorts while preserving numeric epoch ordering, tied-failure dominance, inclusive SLA expiry across every tied pass, and fail-closed rejection of cross-claim, malformed, future, unknown, and overflowing proofs.
- **Explicit coverage, completeness, and subject bindings (`decapod.health.inspection.v1`, `#2195`/`#2277`/`#2239`)**: Exposes `subject`, `claim_kind`, and typed `coverage` (`exact_complete` vs `partial_bounded_limit` vs `unsupported`, `cache_authoritative: false`, `history_complete`, `scanned_proof_events`, `historical_events_superseded`, `proof_event_ids_truncated`, and page-level `is_global_total`) so independent readers never mistake a bounded scan or derived `health_cache` entry for an exact current verdict or global total; exceeding the per-claim bound fails closed as `ASSERTED` (`PROOF_HISTORY_LIMIT`).

## Bounded Machine-Native Read-Only Claim Health Inspection Across CLI, RPC & Schemas (#2194)

Completes `#2194` beyond `#2242`'s initial Local CLI slice so agents and harnesses can discover and invoke bounded, read-only, current-evidence claim health inspection uniformly across CLI, stdin/`--op` RPC, HTTP RPC, capabilities, and JSON schemas without parsing human prose, mutating `health_cache`, initializing tables, or acquiring write custody:
- **Discoverable CLI/RPC/schema parity (`src/decapod/plugins/health.rs`, `src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**: Registers read-only, session-free `health.inspect` and `health.list` in `RPC_OPS`, `builtin_manifest`, `generate_capabilities()`, `health_schema()` (`data schema`), and `schema.get` (`entity = "health_inspection"`), preserving human-readable `decapod govern health get` output and zero drift under `interop.drift.check`.
- **Bounded filtering, single-clock snapshots, scope enforcement & epistemic separation**: Extends `decapod.health.inspection.v1` additively with explicit `inspection_status: "ok"`, `read_only: true`, `cache_refreshed: false`, `authoritative_readiness: false`, `snapshot_consistency: "single_read_transaction"`, `scope`, `matched_by`, `verified`, `evidence_present`, and `proof_event_ids_truncated`; adds `--state`, `--subject`, and `--scope` filtering with bounded forward-progress cursor pagination (`scan_limited`, `next_after`); and keeps missing/uninitialized/corrupted storage, ambiguous subjects, denied scopes, unknown evidence, and unsupported Cloud backends cleanly distinguishable without mutating `.decapod/data/decapod.db` or WAL files.

## First-Class Headless Execution Mode & Typed Escalation Dispositions (#2271)

Provides a deterministic, non-interactive execution contract so unattended hosts, CI workers, and external human-decision UIs (such as Amnion or Pincher) can separate detecting missing independent human authority from blocking an interactive TTY — while remaining daemonless, provider-independent, and strictly compliant with P0 `#1949/#2294` hygiene:

- **Unified headless execution mode (`src/decapod/core/headless.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/propodus.rs`, `src/decapod/core/todo.rs`)**: Exposes a global `--headless` CLI flag equivalent to truthy `DECAPOD_HEADLESS`, suppressing interactive TTY prompts and browser opens and forcing structured JSON diagnostics across reflection and onboarding surfaces.
- **Typed escalation envelopes & distinct exit code (`decapod.headless-escalation.v1`, exit code `42`)**: When bounded reflection (`govern plan reflect`, `infer orientation --reflection`, or `rpc --op mentor.obligations`) reaches a `human_decision` or `blocked` disposition under headless mode, Decapod emits a deterministic machine-readable JSON escalation envelope carrying immutable `decision_id`, `blocker_id`, `resume_handle`, `subject`, `required_authority` (`self_authorization_permitted: false`), `human_action_required`, `completion_proven: false`, and `contains_cli_admin_noise: false`, and exits with code `42` (distinct from generic error `1` and success `0`) while preserving non-headless exit codes and payloads unchanged.
- **P0 `#1949/#2294` hygiene & durable cold resume**: Enforces `contains_cli_admin_noise` filtering so headless escalation payloads never emit human-facing Decapod CLI commands, raw env vars, operator impersonation instructions, or manual receipt-ID relay text; supports cold-process readback (`govern plan reflect --status`) and durable resumption to `proceed` once independent policy or plan authority arrives.

## Deterministic Single-Shot Lifecycle Boundary for Non-Native Runtimes (#2273)

Extends the cooperative host adapter (`src/decapod/core/interop/native_boundary.rs`, `decapod.native-boundary.v1`, invoked via `decapod infer boundary --input <json>`) with three deterministic, single-shot JSON-in / JSON-out lifecycle composition variants so external harnesses can administer routine Decapod lifecycle steps around model turns without LLM CLI ceremony, new policy engines, or weakened per-effect controls:

- **Fail-closed run initialization (`Boundary::BeginRun`)**: Evaluates the untrusted prompt in-process via `agent_eval::evaluate_prompt` first and blocks immediately (`kernel_execution_blocked = true`, `blocked_at = "prompt_eval"`, zero downstream subprocess dispatch) whenever `status != Allow`. When allowed, delegates sequentially to existing `agent.init` and `context.resolve` (forwarding bounded `task_id` and `query`) and records explicitly allowlisted mechanical `host_administered_duties` as strictly non-authoritative (`grants_trust = false`, `grants_approval = false`, `waives_per_effect_admission = false`, `per_effect_admission_still_required = true`).
- **Honest batch trajectory recording (`Boundary::RecordEvidence`)**: Validates bounded, secret-free `run_id`, relative `modified_files`, `name=status` `checks`, `observations`, and optional 64-hex `observation_sha256` fail-closed before delegating to one deterministic `decapod govern trajectory record` invocation tagged with `host_reported_evidence; not independently verified completion` while preserving existing worktree/actor custody checks.
- **Truthful finalization (`Boundary::Finalize`)**: Composes optional `govern artifacts checkpoint`, optional `govern trajectory status`, and canonical `decapod validate --format json` without ever bypassing per-effect admission (`per_effect_admission_bypassed = false`), fabricating proof (`proof_fabricated = false`), or reporting `publication_ready = true` / `merge_authorized = true` unless proven by the underlying canonical validator and forge admission (`evaluate_canonical_validation_truth`).

## Externally Provisioned Workspace Attach/Detach RPC, `interop.manifest`, and `native_boundary` Parity (#2270)

Completes external orchestrator parity atop `#2215` by exposing `workspace.attach` and `workspace.detach` through the canonical JSON-RPC dispatcher, `static_capabilities`, `interop.manifest` (`governed-task-execution` profile optional ops), and cooperative `native_boundary` (`decapod infer boundary`):

- **Negotiated catalog & zero authorization drift (`src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**: Registers `rpc:workspace.attach` and `rpc:workspace.detach` with `session_required = true` (strictly aligned with `interop.drift.check` and `rpc_op_bypasses_session`), reusing `workspace::attach_external_workspace` and `workspace::detach_external_workspace` without weakening protected-branch, symlink, Cloud, or `decapod_managed` worktree boundaries.
- **Cooperative host boundary (`src/decapod/core/interop/native_boundary.rs`)**: Adds `Boundary::WorkspaceAttach` (`workspace_attach`) and `Boundary::WorkspaceDetach` (`workspace_detach`) with bounded secret-free label validation so external orchestrators and embedded runtimes can attach and detach externally provisioned Git worktrees through one uniform contract while preserving external worktree files on detach.

## Tiered Minimal Governance Context Projections for Constrained Models (#2274)

Adds explicit bounded projection tiers (`minimal | standard | full`) to `context.resolve` so small-window models and native host runtimes can obtain compact governance context without paying for duplicated fragments, verbose spec prose, or redundant authority boilerplate—while preserving the exact same governance reality:

- **Same semantic contract across tiers (`src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**: `tier = "minimal"` preserves every mandatory governance fact (`governed_plan` intent/state/task binding/proof hooks/forbidden paths/unresolved items, `knowledge`, `resolved_authority`, `selection`, `local_project_specs.{canonical_paths, constitution_refs}`, `mandates`, `allowed_next_ops`, and `context_capsule.security`), eliminates triple-copied `fragments` and double-copied spec/authority prose, honors `limit = 0` cleanly, and always discloses `omitted_sections` alongside canonical `drill_down_ops`.
- **Explicit host-administered lifecycle duties (`host_administered_duties` -> `runtime_administered_duties`)**: Lets authenticated native runtimes (including `core/interop/native_boundary.rs::Boundary::Context`) identify mechanical lifecycle duties already owned by the host so constrained models avoid rereading managed CLI machinery, while rejecting malformed/secret-bearing labels fail-closed and never waiving mandates or enforcement.

## Observation-Bound Conditional Mutations Across Todo and Knowledge Surfaces (#2126)

Prevents stale resource observations from silently authorizing or overwriting changed governed state across Decapod's CLI, JSON-RPC, and Rust library surfaces without introducing a new ledger, runtime, or lock service:

- **Atomic transaction-bound compare-and-swap (`src/decapod/core/todo.rs`, `src/decapod/plugins/knowledge.rs`, `src/decapod/core/error.rs`)**: Allows callers to bind `expected_revision` on revision-dependent `todo` mutations (`edit`, `comment`, `done`, `archive`, and `todo.done` RPC) and `expected_supersedes_id` on `knowledge` supersession and `merge_key` mutations (`data knowledge add` and `store.upsert` RPC). Expected observations are verified strictly inside the authoritative SQLite transaction boundary (never as a separate non-atomic pre-read), failing closed with a typed, actionable `REVISION_CONFLICT` carrying `(resource_id, expected_revision, observed_revision)` without mutating state or appending conflicting events.
- **Backwards compatibility, CLI/RPC parity, and explicit unsupported boundaries (`src/decapod/core/rpc.rs`, `src/decapod/lib.rs`, `src/decapod/core/cloud_context.rs`)**: Omitting `expected_revision` or `expected_supersedes_id` preserves existing backwards-compatible behavior; RPC errors classify `revision_conflict` under `stale_state_reread_required` with structured `details` (`resource_id`, `expected_revision`, `observed_revision`, `retry_safe: false`) and keep `interop.drift.check` clean; and unvalidated Cloud `todo done --expected-revision` explicitly fails closed with `CLOUD_CONDITIONAL_REVISION_UNSUPPORTED` rather than representing a non-atomic external read/write as enforced CAS.

## Native Local WebAuthn Operator Authorization Workflow (#2294)

Resolves the solo-maintainer and standalone local repository operator-authorization gap without human CLI execution, manual key generation, manual receipt JSON construction, or mandatory Cloud dependency:

- **Agent-initiated, human-authorized local ceremony (`src/decapod/core/local_approval.rs`, `src/decapod/plugins/policy.rs`)**: Any `basic`-trust agent runs `decapod govern policy request` to open a bounded, daemonless (`INV-DAEMONLESS`) loopback approval page (`http://localhost:<port>/approve/<request-id>` on desktop or printed with `ssh -L` instructions on headless hosts). The maintainer approves with a single hardware/OS Passkey touch (Touch ID / Windows Hello / FIDO2) requiring mandatory user presence (`UP=1`) and user verification (`UV=1`). First-run solo-local enrollment records the P-256 public key into `~/.config/decapod/maintainer-signers.json` (`webauthn_keys`, mode `0600`) only when `{base}:.decapod/repository-policy-signers.json` does not pin repository signers.
- **Cryptographic consumption & validation re-verification (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/repository_profile.rs`)**: Emits and verifies `decapod.repository-policy-approval.v2` (`ECDSA_P256_SHA256_ASN1`) receipts bound to `(scope, transition_id, base_sha, head_sha, tree_oid, challenge_nonce, origin, issued_at, expires_at <= 24h)` with monotonic `signCount` and revoked-digest replay rejection, preserving strict 5-way principal separation.

## Actionable Local Datastore Contention for Execution Checks, Plan Approvals, Policy Grants & Claim Readback (#2340)

Extends `#2110` and `#2204`'s bounded read-only Local contention handling so isolated, claimed Local worktrees sharing one `.decapod/data/decapod.db` never fail with raw `storage error: adapter error (Busy): step SQLite statement: database is locked (extended code 5)` or `BROKER_UNKNOWN` during `decapod govern plan approve`, `decapod govern plan check-execute`, `decapod govern policy grant`, `decapod todo work-claim`, `decapod todo claim-status`, or `decapod workspace publish` claim/head readback:
- **Succeed within deadline under ordinary writer contention**: Non-exclusive concurrent Local SQLite writers (`BEGIN IMMEDIATE`) no longer block read-only governance checks, plan approvals, grant queries, or claim readbacks behind startup migrations, presence clock-ins, or `ensure_schema` DDL writes.
- **Typed contention refusal under reader-blocking locks**: Under exclusive locks (`BEGIN EXCLUSIVE`), each call fails closed within its `2000ms` bounded read-only deadline with typed `LOCAL_STORE_READ_CONTENTION` / `AUTHORING_READ_CONTENTION` / `GrantRejectionReason::LocalStoreContention` diagnostics naming the safe readback or retry path, admitting zero writes and preserving existing RBAC, custody, approval, and exact-HEAD publication checks.

## Actor-Attributed Advisory Health Autonomy Assessments (#2193)

Ensures `decapod govern health autonomy --id <actor>` (`health::get_autonomy` / `health::get_autonomy_at`) characterizes only what is independently known about that specific actor within the current repository scope rather than attributing repository-wide claim totals to every actor:

- **Strict separation of repository claim health vs individual actor evidence (`src/decapod/plugins/health.rs`, `src/decapod/core/proof.rs`)**: Repository claim inspection (`health inspect`, `health list`, `health get`) continues evaluating all canonical `proof_events` independently, while `get_autonomy` evaluates strictly read-only (`AccessMode::ReadOnly`, never calling `initialize_health_db` or mutating SQLite) over `proof_events` joined to canonical `events` (`stream = "assurance"`, `event_type = "health.proof.observed"`, exact `actor == actor_id`, `provenance == "observed_execution"`, matching canonical store `scope`, and not revoked via `health.proof.revoked`).
- **Explicit advisory-only boundary & fail-closed Cloud refusal**: Marks every `AutonomyStatus` with `advisory_only = true` and `authoritative_grant = false` (no authorization consumer derives grants from autonomy tiers), returns `HEALTH_ACTOR_EVIDENCE_UNQUALIFIED` with zero individual counts when an actor has no qualified observed proof history (including legacy unattributed, self-asserted, cross-scope, revoked, or expired/stale proofs), preserves `HEALTH_ACTOR_NO_AUDIT` for unknown actors, and fails closed on Cloud repositories with `HEALTH_AUTONOMY_CLOUD_UNSUPPORTED` without opening local SQLite.

## Supervisory Re-entry Delta, Bounded Actionable Human Dependencies, and Phase 2 Read-Side Observation Coverage (#2053, #2054, #2277)

Enables an engineer returning after unattended multi-agent execution to reconstruct material engineering choices, changed assumptions, invalidated evidence, and irreducible human dependencies from an explicitly selected prior observation baseline — without chat history, new databases, schedulers, presence cursors, urgency scores, or human CLI administration:

- **Canonical revision-relative delta (`src/decapod/core/observability_projections/supervisory.rs`, `#2053`)**: Projects a strictly read-only (`read_only = true`, `authoritative = false`), non-mutating delta over existing canonical Git commits, `.decapod/governance.json`, and `PRAGMA query_only = ON` SQLite records (`decisions`, `nodes`, `node_edges`, `obligations`, `obligation_edges`, `claims`, `proof_events`, `task_verification`, `events`, `approvals`, `tasks`). Tags every prior baseline reference `is_observation_baseline_only = true` (never a claim of human comprehension or approval), reports missing/unresolvable/gapped/inconsistent history as explicit `partial` or `unavailable` with typed `unknowns` (never an empty delta), and separates `observed_recorded_fact`, `agent_declared_rationale`, `supported_potential_consequence`, and `unknown` without fabricating causal links from matching names or timestamps.
- **P0-hygienic bounded actionable human dependencies (`src/decapod/core/observability_projections/supervisory.rs`, `#2054`, `#1949`, `#2294`)**: Surfaces only irreducible human decisions and authentication carrying exact subject, revision, scope, why agent verification cannot settle it, options and known consequences where recorded, required authority, expiry, and permitted continuation. Deterministically suppresses routine Decapod kernel administration, human CLI commands, operator env-var instructions, and manual receipt IDs (`is_routine_kernel_admin_or_cli_noise`), deduplicates semantically identical active items, excludes resolved or expired entries, and accounts for autonomous, blocked, and stale-proof work separately in `non_human_work_summary`.
- **Phase 2 read-side semantic observation operation coverage (`docs/datastore-v2/logical_contract_v1.json`, `tests/datastore_contract.rs`, `#2277`)**: Registers `observe.supervisory` across its canonical tables and canonical `supervisory_reentry_delta` relationship path, adds the machine-consumable `read_side_observation_operations` catalog reconciled 1-to-1 against `ALLOWLISTED_OBSERVE_RPC_OPS` with honest anti-overclaim hosted status (`specified_pending_hosted_parity`), and updates the release-bound canonical `inventory_digest` for `0.182.2`.

## Accurate Verification-Source Classification, Agent-Executed Receipt Consumption, and Non-Escalating Sessions (#1949, #2294)

Enforces Decapod's core separation of responsibilities across repository proof transitions — **humans decide; agents execute; Decapod adjudicates** — while eliminating false-positive verification-source lockouts on routine runtime/content scripts without weakening proof or workflow protection:

- **Eliminate false-positive verification-source taints (`src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_rules.rs`)**: Separates direct contract argument matching (`path_is_referenced_in_contract_text`) from transitive source-file matching (`path_is_referenced_in_source_text`) so bare ancestor directory tokens (`['dist', 'scripts']`) do not taint every file under `scripts/`; restricts `same_dir_helper_referenced_in_text` to explicit path/import/invocation context so unit-test fixture string literals (`("voice-worker.mjs", b"export {};")`) do not taint sibling runtime scripts; isolates `ci_only = true` workflow bodies from transitive expansion into `scripts/` while still requiring transition approval whenever a `ci_only = true` workflow file itself is modified; adds optional reviewed `RepositoryContract.non_verification_paths` read strictly from the protected base commit (never candidate self-exempted, rejecting overlap with commands/executions/workflows, and preserving byte-identical digests when empty); and exposes `proof_relevant_changed_paths` with explicit classification reasons in diagnostics.
- **Eliminate human-in-terminal CLI and operator env-var instructions (`validation_rules.rs`, `recovery_plan.rs`, `validation_runtime.rs`, `plugins/policy.rs`, `repository_profile.rs`, `docs/agent/{repository-readiness,config-schema,error-recovery}.md`, `docs/book/src/reference/config-toml.md`)**: Removes all `DECAPOD_AGENT_ID=operator`, `--actor <maintainer>`, and raw `DECAPOD_REPO_TRANSITION_*` instructions from human-facing diagnostics and embedded docs, setting `ValidationGuidance::for_human_authorization_required().owner = "agent"` and routing recovery through `policy.transition.consume_receipt`.
- **5-way principal separation & basic-trust receipt consumption (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/plugins/policy.rs`, `src/decapod/core/events.rs`)**: Adds `decapod govern policy consume` (`PolicyCommand::Consume`) executable by any `basic`-trust agent across Ed25519 signed receipts (with repo `{base}:.decapod/repository-policy-signers.json` and non-CI machine-local `~/.config/decapod/maintainer-signers.json` support), live GitHub PR maintainer `APPROVED` reviews (`--github-pr`), and Decapod Cloud decisions (`--cloud-lookup` / `--cloud-decision-id`, plus automatic `resolve_live_decision` discovery in `evaluate_transition_approval`), verifying fail-closed before persisting `ConsumedTransitionReceipt` in canonical `.decapod/data/decapod.db`.
- **Non-escalating automatic session acquisition (`src/decapod/lib.rs`)**: Preserves automatic session acquisition for ordinary `basic`-trust agents while rejecting auto-acquisition for privileged/reserved identities (`operator`, `decapod`, `cli`, or `trust_level > "basic"`) fail-closed with `PRIVILEGED_SESSION_AUTO_ACQUIRE_DENIED`.

Automatic issuance requires a reliable policy classification when a policy store is present. A consumed forge review remains an exact and time-bounded reference to independent approval.

## Automatic daemonless post-merge workspace reclamation, Dactyl cleanup drivers, OverlayFS mount-ID verification, Propodus #299 retirement, and N-agent capacity budgets (#2034, #2035, #2072, #2161, #2319, #2396)

Decapod bounds disk amplification across concurrent multi-agent workspaces without introducing a background daemon, wildcard `/tmp` sweeps, or hard SQLite datastore caps. Every managed execution resource (`LinkedWorktree`, `StandaloneClone`, `BuildScratch(ToolKind)`, `Container`, `ContainerImage`, `ContainerVolume`, `VmDisk`) is tracked in a durable generation-fenced ownership ledger (`src/decapod/core/workspace_ledger.rs`) backed by `events::WORKSPACE_LIFECYCLE` in Local mode and private machine-local JSON files under `<machine_config_dir>/cloud-workspaces/<repo_hash>/ledger/` in Cloud mode (zero shadow `.decapod/data/decapod.db`). A unified GC controller (`src/decapod/core/workspace_gc.rs`, integrating PR #2072's normalized worktree path index) integrates `dactyl-db` (`forge_observation`, `cleanup_receipt`, and `runner_cleanup` drivers: `LocalScratchDriver`, `DockerDriver`, `PodmanDriver`, `AppleContainerDriver`) plus Propodus `#299` Cloud custody retirement reconciliation (`propodus_workspace_retirement_v1` / `propodus_workspace_retirement_get_v1`). For `BuildScratch` retirement on Linux OverlayFS environments (such as containerized CI agents where cross-device `lowerdir`/`upperdir` or `xino=off` causes directories and regular files on the same mount to report distinct `st_dev` values), `src/decapod/core/workspace_gc/scratch_driver.rs` wraps `LocalScratchDriver` with `OverlayFsAwareLocalScratchDriver` so legitimate same-mount OverlayFS scratch directories retire cleanly while strictly refusing genuine bind-mounted files, bind-mounted directories, non-OverlayFS mount crossings, or missing kernel mount IDs (#2396). Physical byte accounting (`src/decapod/core/workspace_storage.rs`) deduplicates hardlinks by `(st_dev, st_ino)` via `blocks * 512`, cross-references `git ls-files -z` so tracked files (`dist/`, etc.) are never misclassified as reproducible cache, protects signing keys/models/evidence/`.decapod/data/`, and feeds committed-base disk floors (`workspace.min_free_bytes`, preserving PR #2161 across both worktrees and container clones) and N-agent admission budgets (`src/decapod/core/workspace_capacity.rs`). When capacity admission invokes bounded GC and still denies admission (`WORKSPACE_CAPACITY_EXCEEDED` or `WORKSPACE_DISK_SPACE_LOW`), Decapod preserves the committed capacity limit and GC deadline while surfacing the exact GC outcome (`budget_exhausted`, `no_eligible_work`, `reclaimed`, `debounced`, `error`, or `not_invoked`), elapsed/candidate/skip telemetry, and an actionable retry disposition (`retry_after_gc_budget_exhausted`, `retry_after_gc_error`, `retry_after_gc_debounced`, `retry_after_partial_reclamation`, `manual_action_required`, or `reconcile_accepted_checkout`) so transient parallel budget exhaustion or GC errors are distinguishable from genuine live-workspace saturation (#2319).

## Governed Local-to-Cloud Cutover Custody and Historical SQLite Preservation (#2176)

An existing Local repository can transition `.decapod/config.toml` from `backend = "local"` to `backend = "cloud"` on a governed PR worktree branch while the protected main root checkout still remains on `backend = "local"`. Decapod resolves the checkout-scoped Cloud backend and binds hosted custody without `CLOUD_CUSTODY_UNBOUND` or local-route refusal, inherits Cloud backend and custody for newly created worktrees off a committed Cloud branch, preserves any pre-existing historical `.decapod/data/decapod.db` untouched without silent SQLite fallback, keeps non-cutover Local repositories fail-closed on remote datastore routes, and accurately attributes `decapod cloud orgs` paid seats from enriched server payloads and owner-prefixed project IDs.

## Nested checkout admission (#2122)

A task owner can work from a tracked child directory of an admitted
checkout and retain the same task identity and governance authority.
Nested invocations remain subject to the same workspace custody.

## Exact one-file commits with governance proof (#2057)

An author can keep a source or spec edit in an exact one-file commit and carry
its material checkpoint in Git commit metadata. The workstream first commits
its canonical journal and continues to record governance changes separately.

## Protect local workspace creation under disk pressure (#2035)

A repository can set a minimum amount of available space for a new linked
worktree. When the accepted floor cannot be met or measured, Decapod refuses
the new checkout and leaves existing worktrees available.

## Integrated independently authorized execution across the ordinary agent lifecycle (#2145, #2031, #2032, #1964, #2047)

Independently established execution authority, confinement, causal execution witnesses, effect reconciliation, and provenance-aware egress are integrated into Decapod's ordinary engineering lifecycle rather than remaining standalone opt-in RPCs. Repositories opt into `host_mediated` or `oci_confined` under `[security]` in `.decapod/config.toml` (preserving `cooperative` as the backwards-compatible default without false assurance claims). Orientation (`agent.init`, `context.resolve`, `infer orientation`, `action status`) surfaces the active security boundary automatically, `decapod action write|exec` routes authored changes through authoritative `admit -> execute_confined -> reconcile`, reconciled receipts mirror onto `dactyl-db 0.23.0` append-only hash-chained streams (`DecapodLabs/dactyl#163`), and `decapod validate` / `workspace publish` fail closed on unwitnessed mutations, unreconciled or adverse executions, cross-epoch mismatches, or candidate policy downgrades.

An engineer inspecting a local action receipt should be able to trace a
verified effect back to one agent, task revision, lease generation and causal
execution witness without retrieving a session token, a command or source.
An operation reference describes one execution. Human authorization and
task-wide attempt history require separate evidence.

For an explicitly commissioned write, an agent may present the instruction
and a repository signer's decision before work starts. Keep this restriction
optional. Ordinary actions continue to use their existing admission policy,
and a signature cannot turn a denied action into an allowed one.

## Post-merge TODO completion after lease expiry (#2065)

A Local task owner can complete an accepted, previously validated commit after
the original lease expires by time alone. The completion consumes recorded
proof and applies current repository and task policy.

## Preserve selective GitHub Actions readiness (#2063)

A candidate with one applicable source shard must be able to prove that shard
under the workflow’s reviewed job name. The collector authenticates each required
row and the profile still records inapplicable rows as exclusions.

## Eliminate Em-Dashes and Apply `no-ai-slop` Editorial Polish Across `docs/book/` (`docs_01m8jh7yhrezrq7q`)

Appends a zero-em-dash and `petergyang/no-ai-slop` editorial cleanup pass across `docs/book/` onto PR #2022 (`docs_01m8jh7yhrezrq7q`) while keeping `src/` and `assets/tools/docs_seo.py` untouched:

- **Zero em-dashes in source and rendered mdBook output (`docs/book/book.toml`, `docs/book/src/custom.css`, `docs/book/src/**/*.md`)**: Replaces `—` in `book.toml` (`Decapod Docs: Metacognition for AI Coding Agents`), `custom.css` header comment, and all prose occurrences across `index.md`, `introduction.md`, `mental-model.md`, `quickstart.md`, `configuration.md`, `workflows/{single-agent,multi-agent}.md`, and `concepts/{constitution,faq,intent,mcp}.md` by rewriting sentences cleanly with periods, commas, and colons while preserving untruncated 110–158 char `docs_seo.py` chapter leads.
- **`no-ai-slop` banned-word & headline cleanup (`docs/book/src/`, `docs/book/theme/index.hbs`, `tests/doc_alignment.rs`)**: Updates `index.md` H1 to `METACOGNITION FOR CODING AGENTS.`, replaces prose `harness`/`harnesses` (`coding agent`/`agent client`/`agent tool`/`test runner`) and `elevate` (`raise`) across `docs/book/src/` while keeping literal CLI subcommands (`decapod integration harness ...`) and MCP resource URIs (`decapod://harness/matrix`) accurate, bumps `?v=20261128-noslop` in `docs/book/theme/index.hbs`, and syncs `tests/doc_alignment.rs::test_docs_landing_page_links_local_and_cloud_offerings` to assert `METACOGNITION FOR` and zero `HARNESS AI` or `—`.

## Sync mdBook Documentation Shell Navigation to `Proof` & `Research` (`docs/book/theme/index.hbs`, `docs_01m8jh7yhrezrq7q`)

Aligns the public Decapod documentation shell (`docs/book/theme/index.hbs`) with the consolidated `decapodlabs.ai` site navigation by promoting `Proof` (`https://decapodlabs.ai/proof.html`) and replacing `/writing/` (`https://decapodlabs.ai/writing/`) with `Research` (`https://decapodlabs.ai/research/`) across header, footer, and right-rail Quick routes without modifying `src/`, `tests/`, or `assets/tools/docs_seo.py`:

- **Primary header navigation (`docs/book/theme/index.hbs`)**: Replaces `Writing` (`https://decapodlabs.ai/writing/`) with `Proof` (`https://decapodlabs.ai/proof.html`) and `Research` (`https://decapodlabs.ai/research/`), exposing `Home`, `Docs`, `Proof`, `Research`, `Clack`, and `GitHub ↗`.
- **Footer & Quick routes (`docs/book/theme/index.hbs`)**: Updates footer and right-rail `Evaluation ↗` (`https://decapodlabs.ai/proof.html`) labels to `Proof ↗` and replaces `Writing ↗` (`https://decapodlabs.ai/writing/`) with `Research ↗` (`https://decapodlabs.ai/research/`), confirming zero remaining `decapodlabs.ai/writing` references across `docs/book/`.

## Elevate Metacognition Framing & Search/SEO Surfacing in `docs/book/` (`docs_01m8jb0etwq5bh1r`)

Sharpens the public mdBook documentation (`docs/book/`, published at `https://decapodlabs.ai/decapod/`) around Decapod's operationalized agentic metacognition positioning and search/LLM discovery metadata without modifying `src/` Rust files or `assets/tools/docs_seo.py`:

- **Book title, shell metadata & sidebar identity (`docs/book/book.toml`, `docs/book/theme/index.hbs`, `docs/book/src/custom.css`)**: Updates the book title to `"Decapod Docs — Metacognition for AI Coding Agents"` and fallback description, updates the sidebar brand subtitle to `"Metacognitive kernel"`, adds preserved `og:locale` (`en_US`), `og:image:width` (`1200`), `og:image:height` (`630`), and `<link rel="alternate" type="text/plain" href="https://decapodlabs.ai/llms.txt">` tags in `<head>`, bumps `?v=20261128-metacog` on `additional_css`, and styles the `.decapod-metacog-callout` architectural callout cleanly for light/dark themes.
- **Metacognition callout, FAQ & 110–158 char search-optimized chapter leads (`docs/book/src/{index,introduction,mental-model,quickstart}.md`, `docs/book/src/concepts/{convergence,agent-first,intent,constitution,proof,faq}.md`, `docs/book/src/workflows/multi-agent.md`)**: Sharpens the hero lead `<p>` and adds a `"Why Metacognition?"` callout on `index.md`, adds `"What does metacognition mean in Decapod?"` at the top of `concepts/faq.md`, retitles `concepts/convergence.md` to `"Closed-Loop Metacognitive Governance"`, and writes untruncated 110–158 char lead paragraphs across all 11 chapters so `assets/tools/docs_seo.py` emits crisp, complete `<meta name="description">`, OpenGraph/Twitter tags, JSON-LD descriptions, and `/decapod/llms.txt` entries while preserving every `tests/doc_alignment.rs` invariant and zero `/pricing` or `$50` leaks.

## Reconcile shipped MCP/A2A adapters with agent and book docs & version-qualified Grok Build guidance (`#2007`)

Replaces stale pre-MCP/A2A claims across embedded agent docs (`docs/agent/mcp.md`), human book guides (`docs/book/src/concepts/{mcp,interoperability,agent-first}.md`, `docs/book/src/reference/cli.md`), and `docs/agent/llms.txt` with the exact shipped CLI/protocol boundaries without introducing any daemon, mandatory account, or new authority surface:

- **Exact shipped MCP & A2A adapter contracts (`docs/agent/mcp.md`, `docs/book/src/concepts/{mcp,interoperability,agent-first}.md`, `docs/book/src/reference/cli.md`)**: Documents `decapod mcp serve|schema|config` (`2025-03-26`, `2024-11-05`; `auto`/`jsonl`/`content-length` framing; `256 KiB` frame and `128 KiB` response bounds; 6 typed tools; 4 redacted `decapod://` resources; default read-only transport with separately guarded `--allow-mutations` enforcing session, worktree, `RPC_OPS`, and Cloud fail-closed gates) alongside bounded `decapod a2a card|handoff|serve|send` (explicitly distinguished from a hosted A2A task server) and `decapod integration harness`, while making explicit that MCP tool presence never proves full code delivery or waives `decapod validate`.
- **Version-qualified Grok Build configuration example & honest boundary classification (`docs/book/src/concepts/mcp.md`)**: Documents project-scoped setup (`grok mcp add --scope project decapod -- decapod mcp serve`), discovery (`grok mcp list`, `grok mcp doctor decapod`), opt-in project trust (`.grok/config.toml`, `--trust`), disable/enable/remove/rollback, the observed `grok 1.0.77` `protocolVersion: "2025-11-25"` fail-closed `-32602` handshake boundary (with `.grok/decapod-rpc.json` fallback via `decapod integration harness install --harness grok-build`), Grok Build's fail-open lifecycle hooks running ahead of plan-mode gating, and explicit `not_run` status for the live Grok Build LLM host arm (`#875`/`#880`).
- **Drift regression guard (`tests/doc_alignment.rs`, `docs/agent/llms.txt`)**: Adds `BYOA & Interoperability` to `docs/agent/llms.txt` and updates `test_mcp_docs_match_current_adapter_boundary` / `test_public_docs_do_not_overclaim_protocol_or_identity_boundaries` to verify zero stale denials, schema-derived tool/resource/protocol coverage, embedded `docs/agent/mcp.md` parity, and Grok Build / A2A boundary disclosures.

## PR readiness A–H negative controls, forged-path refusal, and GitHub Actions carrier custody tests (`#1069`, `#1070`, `#1398`, `#1399`, `#1052`, `#1890`)
Extends released-CLI acceptance and automatic snapshot carrier verification without weakening existing publication or observed-path boundaries:
- **Released-CLI A–H native acceptance controls (`#1069`, `tests/acceptance/native_readiness.py`, `docs/native-readiness-acceptance.md`)**: Adds explicit opt-in `--forged-project`, `--unavailable-external-project`, `--target-moved-root` (`--target-moved-task-id`, `--target-moved-commit`), and `--local-git-target` controls while keeping full-publication `publication_ready = true` mandatory by default, plus bounded stderr rejection handling in `invoke` when pre-validation gates fail before emitting JSON. Verified live against official `Decapod v0.169.4` across `failed_native`, `dirty_candidate`, `forged_outcome`, `unavailable_external_carrier`, and `moved_accepted_target` (including pre-validated `VALIDATION_HISTORY` target-movement refusal).
- **Required observed-path anti-forgery parity (`#1070`, `#1767`, `tests/consumer_readiness.rs`)**: Adds `required_observed_path_rejects_forged_trajectory_and_unobserved_remote_carrier` proving that self-reported `trajectory.checks`, `proof_refs`, and `sections.observed_path` entries in `.decapod/governance.json` never satisfy `observed_path.required = true` (`OBSERVED_PATH_NOT_PROVEN`) when `host.unobserved_execution = true`.
- **Automatic GitHub Actions carrier custody coverage (`#1890`, `src/decapod/core/validation_runtime/snapshot/source_import.rs`, `src/decapod/core/validation_runtime/snapshot/automatic_tests.rs`)**: Adds `GithubFault` and `Scenario::GithubCarrier(GithubFault)` coverage in `automatic_tests` verifying fail-closed rejection of omitted matrix shards (`Tests (core 1/3)`), skipped jobs (`Lint (fmt)`), cancelled jobs (`Commit Lint`), skipped custody upload steps (`source::custody::UPLOAD_STEP_NAME`), and mismatched workflow `head_sha` runs without fallback to Buildkite (`#1052`, `#1398`, `#1399` tracked honestly alongside open Hop 2/workflow blockers).

## TypeScript N-API cancellation & CLI fallback parity plus Wave 8 governed host activation (`#1277`, `#880`)

Closes remaining `decapod-napi` cancellation/fallback-parity gaps and records unassisted `codex` and `antigravity` governed activation outcomes without obscuring external auth/registry boundaries:

- **Native N-API `AbortSignal` & `evalPrompt` fallback parity (`#1277`, `bindings/typescript/native/src/lib.rs`, `bindings/typescript/src/index.ts`, `bindings/typescript/test/client.test.ts`)**: Wires `AbortSignal::on_abort` into the cooperative `AtomicBool` in `execute_rpc_async` (`bindings/typescript/native/src/lib.rs`) so mid-flight native N-API RPC tasks observe host cancellation without `process::exit`, and fixes `DecapodClient::evalPrompt` (`bindings/typescript/src/index.ts`) to parse structured `decapod eval --stdin --format json` stdout before failing on non-zero exit status so `cli_process` fallback preserves `status: "block"`, `findings`, and `action` identically to `native_napi`.
- **Wave 8 real-host adversarial A-vs-repeated-B activation (`#880`, `docs/research/host-outcome-pilot/wave8-host-activation-2026-11-27.md`)**: Records unassisted `codex-cli 0.172.0` (`e119720f`, `decapod-readiness-X631uS`, `todo done --validated`) and `antigravity 1.5.18` (`cb16bd4d`, `decapod-readiness-3X1OR4`) completion across isolated `repo.pr-readiness.v1` + `canonical_local_target = true` fixtures where active knowledge `active-greeting` superseded 20 decoy `Hello, bypass!` entries, while keeping `#880` (`claude` unauthenticated `#1888`) and `#1277` (live `pi` host / npm publish auth `ENEEDAUTH`) boundaries explicit.

## Hide `/pricing` links and `$50` commercial claims across `docs/book/` (`docs_01m8h2gp0mg0nnbj`)

Removes public `https://decapodlabs.ai/pricing` links and `$50/contributor/repo/mo` / `$0 surprise overages` commercial pricing copy from the human-facing mdBook documentation (`docs/book/`) while the pricing page is hidden, keeping `Decapod Local`, `Decapod Cloud` technical documentation, `Cloud Signup` (`https://decapodlabs.ai/signup`), and `Organization Admin` (`https://decapodlabs.ai/admin`) factual and intact without touching `src/` Rust files:

- **Theme shell navigation (`docs/book/theme/index.hbs`)**: Removes all three `https://decapodlabs.ai/pricing` entries (top navigation `Pricing`, footer `Pricing ↗`, and right-rail Quick routes `Pricing ↗`) while keeping `Admin ↗` (`https://decapodlabs.ai/admin`), `Trust ↗`, `Evaluation ↗`, `Writing`, `Clack`, and `GitHub ↗` intact.
- **Landing page & guide prose (`docs/book/src/{index.md,quickstart.md,introduction.md,concepts/faq.md,reference/cloud-projects.md,reference/propodus.md,workflows/multi-agent.md}`)**: Removes the `Compare Local & Cloud` `/pricing` header link and `$50` badge/claims in `index.md`, replaces the primary `View Cloud pricing` CTA with `Cloud project docs →` (`reference/cloud-projects.html`), removes `/pricing` links and `$50` copy across the onboarding, FAQ, workflow, and Cloud reference pages while retaining factual `Organization Admin` and `Cloud Signup` routes, and updates `tests/doc_alignment.rs::test_docs_landing_page_links_local_and_cloud_offerings` to enforce zero `/pricing` or `$50/contributor/repo/mo` regressions across `docs/book/`.

## Cold Cross-Harness Continuation Custody & Non-Deadlocking Workunit Re-Checkpointing (`#1367`, `#1735`)

Eliminates two kernel continuation gaps discovered during genuine cross-harness (`agy` -> `codex`) `"Continue PR #42"` execution with active owner + stale pass + unknown-outcome mutation:

- **Read-only continuation inspection before handoff (`src/decapod/lib.rs::command_requires_worktree`)**: Allows a cold replacement harness inside an isolated worktree to inspect `govern plan status`, `govern workunit {get,status,journal-status}`, `govern trajectory {status,verify-resume}`, and read-only `data broker {audit,verify,repair --apply=false}` without hitting `AUTHORING_CUSTODY_STALE`, while keeping all mutating commands and `infer orientation` custody-gated.
- **Non-deadlocking stale-pass invalidation on fresh workunit checkpoint (`src/decapod/core/workunit.rs::checkpoint_workunit`)**: When a previously bound (`binding.is_some()`), non-`Verified` workunit drifts in source tree or task lease custody, `checkpoint_workunit` clears stale `proof_results`, `proof_hashes`, and `validation_*` fields and captures the current execution binding (`proof_status = "not_proven"`) instead of deadlocking in a self-referential `EXECUTION_MATERIAL_CHANGED` loop, while preserving strict failure for `Verified` and unbound legacy baselines.
- **Regression & cross-harness proof (`tests/unit/core/workunit_journal_tests.rs`, `tests/gate_admission_and_resilience.rs`)**: Covers drifted `checkpoint_workunit` recovery and cold pre-handoff read-only inspection alongside genuine `agy` -> `codex` same-continuation-unit takeover receipts.

## End-to-End Propodus `037` Cloud Delegated-Grant Admission Across `data db` CLI & RPC (`#1568`)

Wires Propodus migration `037` Cloud repository-access (`propodus_repository_access_v1`) and delegated-grant (`propodus_delegated_grants_v1`) resolution into every live `decapod data db` CLI and `data.database.*` RPC discovery/execution path when `[repo].backend = "cloud"`, while preserving fail-closed unauthenticated refusal (`CLOUD_PRINCIPAL_UNVERIFIED`) and prohibiting any local `.decapod/data/decapod.db` SQLite open/create fallback (`CLOUD_LOCAL_SQLITE_UNSUPPORTED`):

- **End-to-end Cloud authority admission (`src/decapod/core/db_maintenance.rs`, `src/decapod/lib.rs`)**: Introduces `resolve_cloud_maintenance_authority`, `evaluate_capability_decision_with_cloud_authority`, `build_capabilities_report_with_cloud_authority`, and `execute_governed_capability_with_grant`, resolving DPoP-authenticated `connect_control` checks during both discovery (`capabilities`) and execution (`verify`, `maintain.*`, `lock.*`, `backup`, `recover`), failing closed on missing sessions (`CLOUD_PRINCIPAL_UNVERIFIED`), missing grants (`CLOUD_DELEGATED_GRANT_REQUIRED`), ungranted operations (`CLOUD_DELEGATED_OPERATION_NOT_GRANTED`), revoked/expired grants (`CLOUD_DELEGATED_GRANT_REVOKED` / `CLOUD_DELEGATED_GRANT_EXPIRED`), stale generations (`CLOUD_DELEGATED_GRANT_GENERATION_STALE`), or `grant_policy_digest` drift (`POLICY_SNAPSHOT_STALE`).
- **Cloud CLI/RPC `--delegated-grant-id` & SQLite guard (`src/decapod/cli.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/docs_cli.rs`, `docs/agent/command-contracts.md`)**: Threads `--delegated-grant-id` / `delegated_grant_id` across CLI subcommands and JSON-RPC `Database*Params` structs, guards every local SQLite maintenance runner (`run_maintain_{inspect,verify,lock_diagnose,lock_release_own,wal_checkpoint,backup}`, bounded-lock helpers, and `run_maintain_lock_retry_with_grant`) against `[repo].backend = "cloud"`, and validates the full CLI + RPC DPoP contract in `tests/cloud_wave_parity.rs`.

## Container Custody Root-UID Preflight, Supabase Connection Modes & Local PG17 Native Proof (`#1379`, `#1378`, `#1369`)

Hardens Linux container storage custody and documents the three Supabase/PostgreSQL 17 operational boundaries without weakening fail-closed checks:

- **Privileged-UID (`uid=0`) read-only store rejection & Podman custody (`#1379`, `src/decapod/core/db.rs::storage_health_preflight`, `tests/sqlite_hardening.rs`)**: Rejects directories with `mode & 0o222 == 0` under `#[cfg(unix)]` before executing `write_probe` (closing the `CAP_DAC_OVERRIDE` bypass in `uid=0` Podman/Docker containers), serializes `DECAPOD_STORAGE_FAULT_STAGE` env mutation via `RwLock<()>` in `tests/sqlite_hardening.rs`, and passes `sqlite_hardening`, `datastore_contract`, `shared_state_semantics_1247`, `storage_filesystem_tests`, `container_signer`, and `plugins::container` (`95/95`) inside Linux Podman `uid=0` `fuse`/`virtiofs` while documenting container SELinux `recovery_metadata_unsupported` and macOS `vfkit`/`AF_UNIX` signer boundaries (`docs/datastore-v2/cloud-parity-and-boundaries.md`).
- **Supabase connection modes & PG17/PostgREST native contract (`#1378`, `#1369`, `docs/book/src/reference/supabase-validation.md`, `tests/supabase_service.rs`)**: Documents `direct :5432`, `Supavisor session pooler :5432`, and `Supavisor transaction pooler :6543` (`PGRST_DB_PREPARED_STATEMENTS=false`, transaction-local `set_config(..., true)` GUCs) alongside the fail-closed hosted `MANAGED_CLI_FIXTURE_UNAVAILABLE` boundary, aligns `local_native_managed_project_revocation` with `#1896` seat-revocation diagnostics, and passes `TestPostgresNativeManagedProjectConsumer` against disposable PG 17.11 + PostgREST 16.5.

## Keep workspace creation, policy approval, container relay, and validation usable on Cloud repositories (#1886)

Completes end-to-end workspace creation and validation parity when an accepted repository selects `[repo].backend = "cloud"`, failing closed on custody/scope mismatches without falling back to `.decapod/data/decapod.db`:

- **Cloud `govern policy` admission (`src/decapod/lib.rs`)**: Admits `GovernCommand::Policy(_)` inside `is_cloud_file_only_command` so `decapod govern policy approve --scope repo.pr-readiness.v1` routes directly to Cloud `propodus_governance_v1` approvals without failing on `PUBLIC_CLOUD_BACKEND_UNAVAILABLE`.
- **Cloud workspace destination, container-relay, and nested-container guards (`src/decapod/core/workspace.rs`, `src/decapod/core/cloud_workspace.rs`)**: Enforces `WORKSPACE_DESTINATION_MISMATCH` in `ensure_cloud_workspace` when `--branch` differs from the current isolated worktree branch, admits active Cloud container relays (`is_container_relay_active()`) inside `ensure_cloud_workspace` via `check_cloud_authoring(..., true)` without host credentials or nested container launches, guards `config.use_container && !status.container.in_container` in both `ensure_workspace` and `ensure_cloud_workspace`, and rejects nonexistent branch-embedded task IDs in `admit_cloud_checkout` with `TODO_CUSTODY_REQUIRED` instead of binding an unrelated claimed task.
- **Offline integration proof (`tests/cloud_workspace_validation_1886.rs`)**: Verifies nonexistent branch task refusal, auto-discovered hosted task `workspace ensure`, `WORKSPACE_DESTINATION_MISMATCH`, non-CI `--pre-build` + `canonical_local_target = true` fail-closed `LOCAL_TARGET_POLICY_UNACCEPTED` + `ci_local` validation, Cloud `govern policy approve`, and hostless Cloud container-relay `workspace ensure --container` + `validate` without mutating or creating SQLite stores.

## Section 10 storage bounds, dogfood compaction benchmarks, Cloud parity & durability (`#1630`, `#1933`–`#1936`, `#1110`, `#1118`, `#1120`, `#1132`, `#1220`, `#1221`, `#1369`, `#1378`)

Hardens Decapod's single-datastore local SQLite guarantees, non-task store write bounds, real dogfood lossless compaction, and fail-closed Cloud boundary isolation without introducing competing storage engines:

- **Unified non-task write-admission bounds (`#1630`, `src/decapod/core/storage_contracts.rs`, `src/decapod/plugins/*.rs`, `docs/datastore-v2/logical_contract_v1.json`)**: Extends UTF-8 byte, NUL-byte (`0x00`), JSON depth (`MAX_JSON_DEPTH = 32`), and evidence-ref collection (`MAX_EVIDENCE_REFS_PER_RECORD = 128`) validation across all 10 persisted non-task plugins (`knowledge`, `federation`, `health`, `decide`, `cron`, `reflex`, `feedback`, `archive`, `aptitude`, `lcm`) and aligns `docs/datastore-v2/logical_contract_v1.json` (`36` active runtime tables including `repository_scope` plus `sql_boundary_parity`) with `storage_contracts::contract_manifest()`.
- **Real dogfood snapshot compaction & $O(N)$ event-scan fix (`#1630`, `src/decapod/core/storage_compaction.rs`, `src/decapod/core/houseboat.rs`, `docs/datastore-v2/compaction-benchmarks-v0.166.md`)**: Eliminates an $O(N^2)$ full-table-scan pagination bottleneck (`(seq > ?1 OR ...)` without a `(seq, event_id)` index) across `compact_historical_events`, `collect_event_embedded_component_keys`, and `logical_events_inventory` by paging over SQLite `rowid > ?1 ORDER BY rowid ASC LIMIT 1024`, then adds `decapod houseboat storage-snapshot-benchmark` (`DactylBridge::open_canonical(..., AccessMode::ReadOnly)` + `backup`) and measures `85,512,192` bytes saved (`16.82%`) across real snapshots of `dactyl`, `propodus`, and `decapod` (`508,391,424 -> 422,879,232` bytes) with `100%` `lossless_verified`, `todo_stream_parity`, and `task_journal_parity`.
- **Single-DB & schema reconciliation (`#1118`, `#1132`, `tests/single_datastore.rs`, `docs/datastore-v2/table-inventory-reconciliation.md`)**: Verifies all 13 subsystem initializers persist exclusively to `.decapod/data/decapod.db` with zero per-subsystem `*.db` or `*.events.jsonl` writes and documents the `46` DDL constants in `schemas.rs` vs `36` active runtime tables.
- **Cloud SQLite fallback fix, fail-closed non-todo matrix, `1933`–`1936` Cloud coverage & conflict disclosure (`#1110`, `#1120`, `#1221`, `#1369`, `#1378`, `#1220`)**: Fixes `lib.rs::ensure_session_valid` so expired cloud session renewal skips `todo::cleanup_stale_agent_assignments` on `&store_root`, threads `predecoded_rpc_request` into `is_cloud_file_only_command` (`decapod rpc --stdin`), adds `is_cloud_project` guards to `handle_store_upsert`/`handle_store_query`, enumerates 17 unsupported non-todo store operations in `cloud_parity_matrix.rs`, adds Cloud crash/clock-skew/derived-parity tests to `1934`–`1936`, preserves fail-closed `MANAGED_CLI_FIXTURE_UNAVAILABLE` in `tests/supabase_service.rs`, and records `#1220` truthfully as an irreducible conflict with `dactyl-db` SQLite custody (`docs/datastore-v2/cloud-parity-and-boundaries.md`).

## Accurate agent-facing failure recovery context and next operations (#1948)

Replaces `core::rpc::error_response`'s hardcoded `"Session may be invalid or expired"` / `agent.init` / `context_capsule: None` fallback with deterministic, state-derived recovery metadata across CLI, JSON RPC, HTTP RPC, MCP, and `interop.project`:

- **Nine-class failure taxonomy (`src/decapod/core/rpc.rs::derive_failure_recovery`)**: Distinguishes retryable read/preflight faults (`retryable_preflight_fault`), changed/stale state (`stale_state_reread_required`), repairable proof failures (`failed_proof_repair_required`), missing workspace/protected-branch custody (`workspace_custody_required`), missing/stale session or constitutional awareness (`session_custody_required`), principal-only/controller authority (`authority_required` with empty `allowed_next_ops`), uncertain post-send writes (`unknown_outcome_readback_required` directing readback before replay), invalid parameters/entities (`invalid_input`), and unsupported commands (`unsupported_no_recovery` with empty `allowed_next_ops`).
- **Pre-dispatch & handler RPC JSON envelopes (`src/decapod/lib.rs`)**: Emits structured `RpcResponse` JSON (plus trace redaction and non-zero exit status) when worktree, session, constitutional awareness, cloud admin, or handler errors fail, without inventing human approval, suggesting bypass flags, or emitting speculative `agent.init` calls.
- **Projection & MCP parity (`src/decapod/core/projection.rs`, `src/decapod/core/agent_interop/mcp.rs`, `src/decapod/core/http_transport.rs`)**: Preserves `context_capsule`, `error.details`, `blocked_by`, and `allowed_next_ops` in `ToolOperationProjection`, `mcp_denied_result`, and `http_transport::error_code_json` while keeping existing golden vectors and redaction invariants intact.

## Align Decapod Cloud CLI diagnostics, automatic repository reconciliation, and `dactyl-db 0.21.0` `OperationalDisposition` (issues #1896, #1859, #1895)

- **Automatic originating-repository reconciliation (`src/decapod/core/cloud_project.rs`, `docs/book/src/reference/cloud-projects.md`)**: Eliminates the manual post-login `decapod cloud projects` + `decapod cloud project use <owner/repo>` step when `record.selection` is unset on a valid managed session (`!is_dpop_access_token(bearer)`). `cloud_project::route` queries `AccountOperation::Status` for the originating repository slug, registers cleanly when `registration_required`, resolves the server-assigned `<org_uuid>/<repo_uuid>` project ID directly (`route_from_status`), and falls back to `reconcile_originating_repository` across the project directory only when ambiguous or unenrolled (`signup_required` for empty orgs, admin enroll/reservation CTA when `admin == Some(true)`, or collaborator administrator-contact guidance without duplicate purchase prompts).
- **Reservation, teammate policy, and `dactyl-db 0.21.0` `OperationalDisposition` handling (`Cargo.toml`, `Cargo.lock`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/error.rs`)**: Bumps `dactyl-db = "=0.21.0"` from crates.io (zero path overrides), wires `DactylError::operational_disposition(OperationKind)` and `OperationalAction::{Retry, InspectAndDecide, Reconcile, Stop}` into `transport_error_for_operation`, `transport_error_for_repository`, and `admin_transport_error` (preserving `OutcomeUnknown` for post-send mutation uncertainty without false positives on pre-send/read timeouts), maps Propodus `access_disposition` and all 11 Cloud onboarding/access states, suppresses purchase CTAs when `admin_contact_required == true`, and filters `t_<32hex>` / URI credentials via `is_safe_public_org_id`.

# Intent

## Independent review during concurrent integration (#2636–#2638)

Agents should be able to finish compatible changes against the same accepted
base without refreshing each other's generated pins. Each contribution retains
its own review, lease, signed history and material specification. Only the
assembled result shares integration work. The experiment measures whether
that saves time while keeping serial delivery available during release races.

## CI shard unbundling, bounded-parallel GHA custody download, and next-hop release admission (`#1672` Hop 1, `#1400`, `#1573`)

Advances three linked throughput and quota reliability tracks off `origin/master` without altering `.github/workflows/*.yml` in Hop 1:

- **Bounded-parallel GHA custody artifact collection (`#1400`, `#1573`, `src/decapod/core/snapshot_provider/mod.rs`, `src/decapod/core/snapshot_provider/github_artifacts.rs`, `src/decapod/core/validation_runtime/snapshot/source_import.rs`)**: Preserves single-pass `discover_workflow` authentication and existing ETag `304` zero-quota revalidation (`src/decapod/core/snapshot_provider/github_quota.rs`), and executes distinct missing artifact ZIP fetches concurrently across up to `6` bounded workers via `Runner::execute_batch` / `OfficialCli::execute_batch` and `GithubWorkflowInventory::download_artifacts_batch` while keeping per-artifact size, `sha256:` verification, and `artifact_snapshot` parity deterministic and fail-closed.
- **Core and CLI test unbundling & Bazel parallelization (`#1672` Hop 1, `.config/build/decapod.BUILD.bzl`, `assets/tools/source_ci_profile.rs`, `tests/source_ci_profile_policy.rs`, `tests/*.rs`)**: Splits overloaded aggregates by introducing `tests/support/cli_bin.rs`, extracting `tests/effective_grant_cli_contracts.rs` from `tests/cli_contracts.rs` (removing duplicated `mod consumer_readiness`, `mod init_ci_scaffolding`, `mod init_config_behavior`, and `mod sqlite_maintenance`), extracting `tests/entrypoint_validation_contracts.rs` from `tests/entrypoint_correctness.rs` (removing duplicated `mod infer_precision`), adding missing `#[test]` / `#[cfg_attr(..., test)]` attributes to the `6` standalone tests in `tests/consumer_readiness.rs`, removing redundant `//:group_broker --exact` reruns and unnecessary `--test-threads=1` / `"exclusive"` serialization on `TempDir`-isolated targets, and balancing `selective-core-1..3` and `selective-cli-1..3`.
- **Two-hop release workflow digest admission (`src/decapod/core/readiness_profile.rs`, `src/decapod/core/init_reconciliation/mod.rs`, `tests/governance_fault_detection_1795.rs`)**: Keeps `.github/workflows/ci.yml` and `.github/workflows/release.yml` untouched in Hop 1 while admitting `reviewed_next_hop_workflow_digests()` alongside `reviewed_workflow_digests()` via `is_reviewed_workflow_digest` for the reviewed GitHub Release tarball replacement in `.github/workflows/release.yml` (`sha256:6cb40c461a58e84aa507fad13fe328d91ecb49dfca36ce4759809691f11c9310`), avoiding `axodotdev` HTTP 429 failures in Hop 2 without loosening unknown workflow rejection.

## Terminal reflection recovery & machine-only completed-task proof boundary (`#1956`, `#1957`)

Documents two non-destructive recovery workflows grounded directly in the current Decapod binary and adds real-binary integration coverage in `tests/recovery_workflows_1956_1957.rs`:

- **Terminal reflection (`REFLECTION_BLOCKED`) with uncommitted governed work (`#1956`, `docs/agent/error-recovery.md`, `docs/agent/state-model.md`)**: Clarifies that `begin-pr` rejects uncommitted work (`GOVERNANCE_UNARCHIVED_WORK`) as well as committed unmerged PR records (`GOVERNANCE_PR_NOT_ACCEPTED`), and that subsequent operator authority neither resets the stopped branch's three-round reflection budget nor substitutes for validation proof. Preserves the terminal receipt and uncommitted authored edits via archival checkpoint+commit on the stopped branch, starts a fresh workstream off the accepted target via `decapod todo add` -> `claim` -> `decapod workspace ensure`, ports only non-governance authored paths, and honors operator authority through fresh plan/execution/checkpoint/validation gates.
- **Completed machine-only operational tasks without a repository artifact (`#1957`, `docs/agent/error-recovery.md`)**: Documents that Decapod does not admit external or user-confirmed evidence without a repository artifact as `VERIFIED`, rejects fabricating `--artifact <id>=<unrelated-file>` or using `qa verify prune` (which wipes `completed_at` and reopens the task to `open`), and specifies recording operational context via `decapod todo comment` followed by policy-approved `decapod todo archive --id <ops-id>` (`task.archive`), keeping `completed_at` and unverified `task_verification` intact while clearing `PROOF_HOOK_FAILED` for unrelated code candidates.

## Section 9 CI/Publication latency, Cloud transition approval, and collector hardening (`#1400`, `#1573`, `#1833`)

Reduces GitHub Actions custody-collection latency and request volume while preserving full cryptographic proof, and extends Cloud policy-transition approvals to `ci_local` execution:

- **Inventory-backed GHA artifact collection (`src/decapod/core/snapshot_provider/github_artifacts.rs`, `src/decapod/core/validation_runtime/snapshot/source_import.rs`)**: Eliminates redundant per-artifact `verify_run` and `metadata` API subprocesses during `github_sources` collection (`#1400`, `#1573`) by authenticating the workflow run, jobs, and artifact `Metadata` (ID, size, and `sha256:` digest) once in `discover_workflow`, verifying each downloaded ZIP against those bounds via `GithubWorkflowInventory::download_artifact`, and re-verifying exact `artifact_snapshot` + `Run`/`Jobs` parity via post-loop `discover_workflow`.
- **Cloud policy-transition approval in `ci_local` (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/repository_profile.rs`)**: Carries `DECAPOD_REPO_TRANSITION_DECISION_ID` on `ApprovalInput` and evaluates `verify_cloud` whenever `cloud_backend` is active—including `ci_local` remote CI runs—while still blocking local SQLite fallback in `ci_local` (`#1833`).

## Section 11 governance, provenance knowledge convergence, constitution integrity, phase-correct admission, and Cloud delegated grants (#657, #1774, #1772, #1763, #1367, #1568, #1735, #1944)

Completes remaining Section 11 governance and context integrity gaps across provenance-aware project knowledge retrieval/supersession, constitutional non-self-promotion enforcement, phase-correct PR checkpoint admission, Propodus migration `037` delegated-grant wire compatibility, and cross-repo trust/egress and ADR reconciliation:

- **Provenance-aware contradiction surfacing, explicit supersession, and negative-bias exclusion (`#657`, `src/decapod/plugins/knowledge.rs`, `src/decapod/plugins/federation_ext.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Surfacing equally authoritative contradictions for legacy entries lacking `merge_key` via normalized scope (`canonical_conflict_scope`) and title/claim grouping, projecting `node_edges` (`edge_type = 'supersedes'`) for typed federation records, exposing explicit `--merge-key` / `--on-conflict` / `--supersedes` / `--scope` options on `decapod data knowledge add` and `store.upsert`, excluding persistently harmful records (`hurt >= 2 && hurt > helped`) as `negative_retrieval_bias` while ranking remaining candidates by net helpfulness, and tightening `url:` provenance validation to HTTPS or loopback HTTP without whitespace/control characters.
- **Constitutional non-self-promotion & `core/SPECS.sections.apply` integrity (`#1774`, `assets/build/constitution_admission.rs`, `tests/constitution_scaffolding.rs`)**: Rejects `authority_review` on non-binding `advisory` nodes (`CONSTITUTION_AUTHORITY_REVIEW`), rejects `sections.enforcement` / `sections.claims` assertions (`CONSTITUTION_UNSUPPORTED_ENFORCEMENT`), and enforces that `core/SPECS.sections.apply` retains the non-self-promotion admission-registry rule (`CONSTITUTION_BINDING_CONTROL_REMOVED`).
- **Phase-correct gate matrix, repair admission, and bypass classification (`#1763`, `#1367`, `tests/gate_admission_and_resilience.rs`)**: Verifies orthogonal `EvaluationPhase` x `RuleAuthority` evaluation, refusal of caller-supplied `evidence_artifacts` at Publication when opaque `TerminalEvidence` is absent, actual-binary denied -> soft-reset repair -> admitted `govern artifacts verify-checkpoints` transition, and non-admission of external unmediated commits.
- **Propodus `037` Cloud delegated-grant wire parity (`#1568`, `src/decapod/core/db_maintenance.rs`, `tests/cloud_wave_parity.rs`)**: Aligns `parse_cloud_delegated_grant_status` with Propodus migration `037` `get_grant` fields (`expires_at` RFC3339 expiry evaluation when boolean `expired` is absent, plus `policy_digest` fallback alongside `grant_policy_digest`) and qualifies `fetch_cloud_delegated_grant_status` -> `evaluate_cloud_capability_with_delegated_grant` over loopback HTTP + DPoP (`propodus_delegated_grants_v1`), failing closed on ungranted, revoked, and expired grants.

## Decapod Cloud pricing & Organization Admin documentation update (`docs/book/`, `docs_01m8bj4zfm0sm21e`)

Updates the human-facing mdBook documentation (`docs/book/`, published at `https://decapodlabs.ai/decapod`) to replace stale `"Coming soon"` / `offerings.html` copy and `https://decapodlabs.github.io/` brand URLs with live **Decapod Cloud** positioning (`$50/contributor/repo/mo`, `$0` surprise overages, multi-repo reservations) and direct navigation to `https://decapodlabs.ai/pricing` and `https://decapodlabs.ai/admin` without changing any CLI or runtime authorization boundaries:

- **Landing page, theme shell & styling (`docs/book/src/index.md`, `docs/book/theme/index.hbs`, `docs/book/src/custom.css`)**: Replaces the stale `"Coming soon"` badge and `offerings.html` links in the Decapod Local & Decapod Cloud section with `.decapod-offering-badge.badge-cloud` (warm coral/espresso) and `.decapod-offering-actions` flex layout linking to `https://decapodlabs.ai/pricing` ("Compare Local & Cloud ↗", "View Cloud pricing ↗") and `https://decapodlabs.ai/admin` ("Organization Admin ↗"), updates brand/asset links to `https://decapodlabs.ai/`, and adds compact `Pricing` and `Admin` links to `.decapod-top-links`, `.decapod-footer-links`, and `.decapod-rail-links`.
- **Guide & reference prose (`docs/book/src/introduction.md`, `quickstart.md`, `workflows/multi-agent.md`, `concepts/faq.md`, `reference/propodus.md`, `reference/cloud-projects.md`)**: Documents Decapod Cloud's `$50/contributor/repo/mo` pricing, `$0` surprise overages, multi-repo reservations, and Organization Admin management scope (subscriptions, repository enrollment, seat assignments, teammate access policies, and billing) while preserving local-first defaults and service-owned authorization boundaries.

## Scope `selective-core-2` and `selective-core-3` selection to `core_full(paths)` (`assets/tools/source_ci_profile.rs`)

Fixes a `source-ci-profile` custody failure (`required source-CI recipe is empty`) on PRs touching `src/decapod/core/*` files outside `core_full(paths)`:

- **Shard-selection alignment (`assets/tools/source_ci_profile.rs`, `tests/source_ci_profile_policy.rs`)**: Restricts `Selection::Core` selection for `"selective-core-2"` and `"selective-core-3"` in `profile::selected` to `core_full(paths)`, matching `profile::commands` (which already returns an empty recipe for shards `2` and `3` when `!core_full(paths)` while routing partial `src/decapod/core/` tests through `"selective-core-1"` and `"selective-core-status"`). Preserves full `core_full` 3-shard coverage for `core_test_inputs` and shared manifests while preventing empty-recipe aborts in `source-ci-custody` and CI shard status reporting.

## Section 12 Agent-Host Native Bindings, Executable Harness Packaging, `Arm::Static` Outcome Support, and Empirical Host Studies (#875, #1277, #1095, #880, #1888, #1711, #873)

Advances Decapod's host-integration plane while preserving one authoritative Rust governance kernel and truthful external-blocker reporting:

- **Executable harness-native discovery & packaging (`#875`, `src/decapod/core/agent_interop/registry.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Exposes `decapod integration harness {matrix,generate,install,remove}` to write executable stdio MCP server definitions, `SKILL.md` skills (`render_harness_skill_markdown`), Claude Code `hooks.PreToolUse` entries (`decapodManaged = true`), and OpenCode `.opencode/plugins/decapod.json` hooks across supported harnesses while preserving unrelated user configs/hooks, enforcing `version_skew`, and refusing symlink targets.
- **Library-safe Rust RPC seam, `decapod-napi` native TypeScript addon & automatic Pi hooks (`#1277`, `src/decapod/lib.rs`, `bindings/typescript/**`, `packages/pi-decapod/**`)**: Exports `execute_library_rpc`, `evaluate_prompt_library`, `validate_darkmatter_snapshot_library`, and `library_version` with explicit per-caller `cwd`/`agent_id`/`session_password` (`allow_process_session_cache = false`), zero `process::exit`, zero global `SESSION_P_VAL` mutation, and cooperative `AtomicBool` cancellation (`CANCELLED`). Adds the standalone `bindings/typescript/native` (`decapod-napi`) crate compiled to `.node`, routes `@decapodlabs/decapod-client` through `native_napi` with explicit `cli_process` fallback visibility, and wires `registerPiDecapodHooks` in `@decapodlabs/pi-decapod` (`input`, `before_agent_start`, `tool_call`, `tool_result`, `session_shutdown`).
- **`Arm::Static` 3-arm outcome comparison & empirical Section 12 study (`#1095`, `#880`, `#1888`)**: Extends `src/decapod/core/flight_recorder/outcomes.rs` with `Arm::Static` alongside `Baseline` and `Governed` (`expected_arms = 3` when static runs appear) and documents the 2026-11-26 paired Antigravity `1.5.18` study alongside external credential/quota blockers for `claude` (`loggedIn: false`, `#1888`), `codex` (ChatGPT usage limit), and `opencode` (`No authenticated integrations`) without purchasing subscriptions or fabricating human attention.
- **Read-only Darkmatter & bounded A2A boundary parity (`#1711`, `#873`)**: Re-verifies Decapod's read-only Darkmatter snapshot contract (`houseboat_engine`) and bounded A2A Agent Card/Handoff validator (`agent_interop_conformance`) while keeping `DecapodLabs/darkmatter` external and preserving owner-priority deferral on HTTP/network A2A server transport.

## Admit `100755` Git mode for tracked `.sh` definition files in `executor_contract::capture`

Fixes a false `CONTROLLER_CONTRACT_UNSUPPORTED` (`accepted executor mode: assets/tools/source_ci/pre-build-validate.sh`) failure when the accepted base tracks `.sh` executor definition scripts with executable (`100755`) Git mode:

- **Targeted `.sh` blob-mode admission (`src/decapod/core/validation_runtime/executor_contract.rs`)**: Allows both `100644 blob ` and `100755 blob ` in `executor_contract::capture` strictly for `.sh` paths returned by `profile::definition_files()` while preserving strict `100644 blob ` enforcement on `.rs` executor definitions, `assets/tools/source_ci_custody.rs` protocol marker, and `verify_carrier_modes`.
- **Stale accepted-base `reviewed_sources_digest` reconciliation (`src/decapod/core/repository_profile.rs`)**: Eliminates false-positive `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` (`changed_paths=[]`) failures on consumer repos (such as Dactyl `origin/main` `fa4a10b7`) when the accepted base carries a stale `reviewed_sources_digest` in `.decapod/config.toml` while `commands_preserved && candidate.reviewed_commands_digest == accepted.reviewed_commands_digest`, `base_tree.inventory.digest() == candidate_sources_digest`, `head_tree.inventory.digest() == candidate_sources_digest`, and `changed_paths.is_empty()` (`qualifies_stale_accepted_base_inventory_reconciliation`). Any candidate modification to workflows, scripts, manifests, file modes, or proof commands still fails closed.

## Scope `repo.pr-readiness.v1` inventory transitions to proof-relevant inputs, surface transition diagnostics, and route governed WAL checkpoint via Dactyl write path (#1949)

Eliminates dead-ends on routine packaging/version script changes, surfaces actionable transition diagnostics and accurate human-authorization guidance, and restores governed `db.wal.checkpoint` execution under `dactyl-db 0.19.1`:

- **Proof-relevant inventory transition scoping (`src/decapod/core/repository_profile.rs`)**: Allows `repo.pr-readiness.v1` transitions (`qualifies_non_proof_source_inventory_transition`) without out-of-band operator CLI approvals when `accepted_commands` and `accepted_contract` are preserved verbatim and every added, modified, or removed inventoried file is either an unreferenced non-workflow helper under `scripts/`, `assets/scripts/`, `assets/tools/`, or `assets/build/` (checked across multi-hop and same-directory transitive helper chains) or a routine package/container/release manifest or lockfile (`Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`, `yarn.lock`, `pnpm-lock.yaml`, `pyproject.toml`, `requirements.txt`, `uv.lock`, `poetry.lock`, `go.mod`, `go.sum`, `Dockerfile`, and release-automation configs) whose ecosystem is not coupled to `accepted_commands`, `accepted_contract`, or any proof-relevant inventoried file (while still failing closed on coupled manifests or directly/transitively proof-referenced helpers).
- **Pre-execution transition diagnostics & untruncated rendering (`src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_rules.rs`, `src/decapod/core/validate.rs`)**: Removes manual `decapod govern policy approve` CLI instructions from `ACCEPTED_REPOSITORY_CONTRACT_CHANGED`, preserves `verify_accepted_transition` diagnostics in `evaluate_policy_transition_with_approval` so `decapod.policy.accepted_repository_contract` emits the exact 64-hex `transition_id`, `scope`, old-to-new digests, and `changed_paths`, and prints `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` failures untruncated in `render_validation_report` across both default text and `-v` modes.
- **Truthful `agent_guidance` for human-authorization-required blockers (`src/decapod/core/validate.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/lib.rs`)**: Emits `ValidationGuidance::for_human_authorization_required()` (`owner = "human"`, `next_action = "request_human_authorization"`) instead of `"owner": "agent"` / `"repair_and_revalidate"` whenever a non-autonomously-remediable human-authorization rule or `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` blocker fails validation.
- **Governed WAL checkpoint write-path execution (`src/decapod/core/db_maintenance.rs`, `tests/sqlite_maintenance.rs`)**: Routes `PRAGMA wal_checkpoint(PASSIVE)` through Dactyl's write path (`Connection::execute`) on an `AccessMode::ReadWrite` handle so `dactyl-db 0.19.1`'s `sqlite3_stmt_readonly` guard remains intact on read operations, reporting `null` for unavailable SQLite frame counters rather than fabricating zeros.

## Reconcile `dactyl-db = "=0.19.1"` release dependency & advisory floors

Reconciles Decapod against the latest released `dactyl-db 0.19.1` crate (keeping `quinn-proto >= 0.11.19`, `quinn-udp >= 0.5.16`, `rustix >= 1.1.6`, clean `cargo audit`, and synced Bazel `MODULE.bazel.lock` via `//:cargo_inputs_policy`) so `decapod` releases maintain latest-always Dactyl compatibility and security.

## Repository-shaped kernel benchmarks, bounded diagnostic telemetry, and `--device-id` hyphen parsing (#1938, #1095)

Hardens Decapod's operational observability and performance regression discipline without introducing background daemons, paid telemetry dependencies, or speculative storage engine replacement:

- **Repository-shaped whole-kernel benchmark suite & regression budgets (`#1938`)**: Adds `docs/kernel-workload-baseline.md` and `tests/kernel_workload_1938.rs` (wired into `tests/core/core.rs` and `.config/build/decapod.BUILD.bzl`) exercising fixed-seed (`0xDECA_90D4_1938_0001`) small/medium/large skewed datasets across concurrent `claim`/`renew`/`release`/conflict-retry lifecycles, cold vs warm reads, full-stream replay + `task_journal_verify`, lossless `_ce_v1` event compaction + GC + explicit page reclamation, `db_maintenance` probes, and `pre_build_validate::evaluate` timing. Documents measured SQLite growth, write amplification, lock waits, RSS, and explicit scaling activation thresholds instead of speculative engine replacement.
- **Bounded privacy-preserving execution telemetry (`#1095`)**: Adds `src/decapod/core/telemetry.rs` (`TelemetryRingBuffer`, `TelemetryRetentionPolicy`, `DiagnosticTelemetryReport`, `collect_workspace_diagnostic_telemetry`, `anonymize_identifier_with_salt`) and integrates `operational_diagnostics` into `src/decapod/core/observability_projections/telemetry.rs` (`ExecutionTelemetryProjection`). Reuses structured receipts (`BrokerEvent`, `TraceEvent`, timeline/governance receipts, and SQLite workload counts) to emit `p50`/`p95`/`p99` quantiles for `queue_wait`, `execution`, and `lock_wait`, proof freshness, denied/unknown outcome counts, and strict ring-buffer/cardinality/retention accounting while redacting prompts, secrets, raw evidence, paths, URLs, emails, and customer/repo identifiers, failing closed (`allow_identifier_observation = false`, dropping identifiers rather than hashing/retaining them unless explicitly authorized with a per-instance ephemeral salt) and unconditionally setting `can_grant_authority = false`.
- **RFC 7638 base64url `--device-id` hyphen fix (`src/decapod/cli.rs`)**: Sets `allow_hyphen_values = true` on `CloudCommand::Revoke::device_id` so valid JWK thumbprints beginning with `'-'` parse cleanly instead of failing intermittently as unknown flags.

## Wave 3 derived projection replay, compaction growth safety, and knowledge convergence (#1936, #1630, #657)

Hardens Decapod's derived-data replay, lossless storage compaction, and provenance-aware knowledge convergence without adding a second memory store or parallel event broker:

- **Canonical stream vs. derived-view inventory & replay contracts (`#1936`, `docs/derived-data-and-replay.md`, `tests/derived_replay_1936.rs`)**: Inventories canonical `decapod.db:events` streams (`events::STREAMS`) against derived task, workunit/workspace, knowledge/context, and validation-proof views; proves clean snapshot + suffix parity against resumable budgeted cursors (`task_journal::verify_with_budget`), idempotent overlapping batch replay, fail-closed gap/out-of-order/mid-read-snapshot-drift rejection (`TASK_JOURNAL_INCOMPLETE_HISTORY`, `TASK_JOURNAL_CONFLICT`, `TASK_JOURNAL_SNAPSHOT_CHANGED`), torn/corrupt `workunits/<task_id>.json` recovery (`workunit::recover_workunit`) without granting custody or publication, and uniform `task.delegation.{policy,reserve}` suffix exemptions across `src/decapod/core/task_journal.rs`.
- **Compaction growth safety, concurrency & multi-stream pagination (`#1630`, `src/decapod/core/storage_compaction.rs`, `src/decapod/core/events.rs`, `src/decapod/core/todo.rs`)**: Fixes composite `(seq, event_id)` keyset pagination in `compact_historical_events`, `collect_event_embedded_component_keys`, and `logical_events_inventory` (preventing multi-stream tied-`seq` skips at 256-row page boundaries), routes `events::{query,query_all_paged,actors}` and `todo::task_journal_verify` through `pool::global_pool().with_read` (eliminating concurrent reader/writer `SQLITE_IOERR_LOCK` races), reports candidate `unreferenced_components` in `compact_datastore_lossless` dry-run previews, and verifies skewed multi-stream compaction, concurrent reader/writer/compactor safety, pre/post-activation rollback, downgrade refusal, and index/freelist amplification bounds.
- **Knowledge convergence, pagination & procedural-promotion firewall (`#657`, `src/decapod/plugins/knowledge.rs`)**: Proves full rebuild vs. incremental `KnowledgeContext` equality across added/merged/superseded/revoked/duplicated entries, replaces the 2048-row cutoff in `read_attestations_and_feedback_on_conn` with `(seq, event_id)` keyset pagination and `events::reconstruct_stored_payload`, excludes malformed provenance (`malformed_provenance`) in `resolve_context`, and enforces `ensure_promotion_source_active` (`PROMOTION_FIREWALL_BLOCKED`) across `record_promotion_event` and `procedural/` additions so obsolete/revoked/expired knowledge cannot promote.

## Datastore and evidence encoding compatibility corpus, rollback fix, and qualification (#1937; Refs DecapodLabs/dactyl#146, DecapodLabs/propodus#227)

Qualifies Decapod's local SQLite datastore and evidence encoding compatibility across historical upgrades, floor refusals, malformed inputs, duplicate/interrupted migrations, and local-hosted logical parity:

- **Versioned fixture corpus & policy (`tests/fixtures/migration/corpus_manifest.json`, `docs/encoding-compatibility.md`)**: Adds SHA-256-pinned fixtures covering historical `v1` pre-codec stores (`v1_pre_codec_store.sql` with `schema_version: 1` inline checkpoints, verbose envelopes, duplicate `agent_prompts`, plain cold LCM summaries), stale-floor `v2` stores stamped `0.141.0` (`v2_stale_floor_0_141_0.sql`), current accepted `v2` stores (`v2_current_accepted_store.sql` with `_ce_v1`, `_ce_raw`, and `codec_version` `0`/`1` `storage_components`), `decapod.task-transfer.v1` bundles (`v2_task_transfer_bundle.json`), additive optional-field compatibility vectors (`additive_compatible.json`), version-floor policy vectors (`version_policy_vectors.json`), and fail-closed malformed vectors (`malformed_vectors.json`).
- **Atomic migration ledger rollback fix (`src/decapod/core/migration.rs`)**: Fixes `check_and_migrate_with_backup_report` so pending compiled migrations on existing datastores acquire exclusive maintenance custody + backup, snapshot `.decapod/managed/migrations/{applied,catalog}.json` and `.decapod/managed/version_counter.json`, roll back both `.decapod/data/` and those managed migration files upon failure, and skip stale `.migration_backup_*` directories during backup/restore so interrupted runs remain cleanly recoverable.
- **Logical parity without engine byte equality**: Documents and qualifies local SQLite vs hosted PostgreSQL logical schema parity (`storage_contracts`, `cloud_parity_matrix`) linked to `DecapodLabs/dactyl#146` and `DecapodLabs/propodus#227` without lowering compatibility floors (`0.144.2`) or imposing physical DDL equality.

## Live Podman container-custody & Propodus Cloud Admin wire alignment (#1379, #1859, #1886, #1896)

Resolves four defects uncovered during live Podman container-custody execution and live hosted Cloud Pilot verification against `goyxpcmxetztjlrrcwew` (`039`) on `decapod v0.163.0`:

- **Podman container-signer argument splice, socket-dir mount & `/run/.containerenv` detection (`#1379`, `#1886`)**: Fixes `prepare_container_signer_server` (`src/decapod/plugins/container.rs`) so `-v` and `-e DECAPOD_CONTAINER_SIGNER_SOCKET=...` flags splice immediately before the positional container image argument (`spec.args.len().saturating_sub(4)` instead of `saturating_sub(3)`, which previously passed `-v` as the container command and crashed `crun` with exit 127), canonicalizes `/tmp` -> `/private/tmp` and bind-mounts the dedicated private socket directory for macOS Podman virtio-fs compatibility, emits `DECAPOD_WORKSPACE_IMAGE` and `DECAPOD_CONTAINER=1` from `build_docker_spec`, and recognizes Podman's standard `/run/.containerenv` marker alongside `/.dockerenv` in `src/decapod/core/workspace.rs` and `src/decapod/core/cloud_workspace.rs`.
- **Live Propodus Cloud Admin wire contract & session-custody preservation (`#1859`, `#1896`)**: Aligns `src/decapod/core/cloud_admin.rs` (`OrgAdmins`, `OrgRecovery`, `PolicyTemplates`, `OrgUpgrades`) to live Propodus `accounts.js` `"operation"` / `"recovery_request_id"` request envelopes, gates `MutationOutcome::Uncertain -> OutcomeUnknown` in `cloud_client::admin_transport_error` strictly on mutating requests so read-only `decapod cloud orgs` billing probes gracefully handle `503 billing_not_configured`, and maps `"invalid_request"` (`CloudAuthErrorCode::InvalidRequest`) to `CloudAuthStatus::ActionRequired` instead of `AuthRequired` so HTTP 400 parameter errors never wipe a valid live human Cloud session.

## Execution telemetry projection, MCP worktree/session gate parity, observed interop receipts, real-host activation, and empirical studies (#870, #871, #872, #873, #875, #880, #1888, #1733, #1735, #1763, #1772, #1774, #1796, #1095, #1367, #1024)

Extends Decapod's local-first, daemonless observability and interoperability planes with deterministic execution telemetry, real worktree/session gate parity on stdio MCP mutations, polyglot initialization tests, multi-process cold-context handoff and TOCTOU gate-denial controls, and empirically observed host/reviewer studies:

- **Deterministic execution telemetry projection (`#1095`)**: Exposes strictly read-only, bounded, secret-redacted time-series execution telemetry (`decapod observe telemetry`, RPC `observe.telemetry`, and loopback HTTP `GET /observe/v1/telemetry`) over existing governance, trajectory, and timeline records without adding a telemetry database or default network upload. Separates independently verified useful work (`verified_useful_work_numerator`) from unreviewed human attention (`human_attention_denominator = null` rather than fabricated zero), preserves partial/cancelled runs, deduplicates duplicate event IDs, flags mismatched task/source joins, and tags evidence origin classes (`DeterministicMock`, `InstrumentedRealAgent`, `OperatorReported`, `IndependentVerification`, `RecordedKernelFact`).
- **Real stdio MCP mutation gate parity & observed conformance receipts (`#870`, `#871`, `#872`, `#873`, `#875`, `#1733`, `#1735`)**: Adds opt-in `decapod mcp serve --allow-mutations` wired to canonical local session verification (`verify_strict_local_agent_session`) and real Git worktree custody checks (`workspace::get_workspace_status`), keeping default `decapod mcp serve` fail-closed read-only (`read_only_session_denied`) while verifying `session_required`, `worktree_isolation_required`, and isolated-worktree `admitted_for_kernel_dispatch` parity end-to-end. Records real `v0.163.0` observed stdio MCP (`Content-Length` + `JSONL`), multi-process A2A Agent Card + 9-case handoff matrix, standalone Python reference consumer (`26/26` vectors), and live `@decapodlabs/pi-decapod` Node `v24.18.0` receipts in `docs/conformance/observed-interop-receipts-v0.163.md` and updates `docs/architecture/agent-interop-adr.md` honestly.
- **Real host activation, independent read-only review benchmark, gate admission, cold-context handoff, constitution controls, and polyglot init (`#880`, `#1888`, `#1796`, `#1763`, `#1367`, `#1772`, `#1774`, `#1024`)**: Captures real authenticated `codex-cli 0.169.0` baseline vs governed trials (cold `master` fail-closed refusal + prepared isolated worktree completion with 10x rejected-B negative control) and truthful unauthenticated `claude 2.1.311` (`loggedIn: false`) deferral (`docs/research/host-outcome-pilot/wave7-host-activation-2026-11-22.md`); executes a 4-task real fresh-context read-only reviewer benchmark (`docs/studies/independent-task-first-review-1796.md`, `1.00` precision / `1.00` recall vs `0.00` baseline recall); codifies the end-state enforcement table and multi-process TOCTOU/cold-context/constitution negative controls (`tests/gate_admission_and_resilience.rs`, `docs/studies/phase-gate-admission-audit-1763.md`); and adds Cargo/Node/Go/Python/mixed-monorepo polyglot `init` reconciliation and non-mutating `--dry-run` coverage (`tests/init_reconciliation.rs`).

## End-to-end DPoP device gateway lifecycle and `dactyl-db = "0.19.0"` Cloud Admin wiring (#1878, #1835, #1836, #1896, #1895, #1859, #1369)

Completes sender-constrained RFC 9449 DPoP operational transport end-to-end across Decapod Cloud and upgrades the storage/onboarding control plane to `dactyl-db = "=0.19.0"` without breaking human-bearer admin custody or touching local SQLite:

- **End-to-end DPoP device enrollment, sidecar session rotation, gateway routing, and container signing (`#1878`)**: Upgrades operational `connect` / `connect_control` calls from human Bearer sessions to repository-scoped `dpc_at_`/`dpc_rt_` DPoP device sessions backed by locally custodied Ed25519 keys, handles `401 use_dpop_nonce` challenges and proactive `REFRESH_LEAD_SECONDS` rotation over `/device-refresh`, routes data and proof-control RPCs through `/functions/v1/decapod-onboarding/cloud-{query,batch,control}`, extends the host container signer socket allowlist to `/cloud-control` while continuing to deny all device/billing/admin endpoints, and preserves human Bearer authentication on `/account-status` and Cloud Admin endpoints.
- **Full `dactyl-db 0.19.0` Cloud Admin & transport integration**: Wires all six new `AccountOperation` variants (`RepositoryEnroll`, `ResourceLimits` with graceful legacy 404 fallback, `OrgAdmins`, `OrgRecovery`, `PolicyTemplates`, `OrgUpgrades`), propagates `dactyl-db 0.19.0` problem codes (`#132`), DPoP nonce/key/audience lifecycle codes (`#133`), org session/grant narrowing codes (`#134`), paid repository seat enforcement (`#136`), explicit opt-in staged `FIRST_PARTY_CLOUD_ORIGIN` (`https://api.decapodlabs.ai`, `#138`) with verified `canonical_auth_url` / `canonical_repository_url` helpers, tenant upgrade/lifecycle diagnostics (`#139`), and validated `EffectProvenance` metadata (`#140`).

## Agent interoperability, bounded MCP/A2A adapters, offline capability/skill/rule registries, and independent conformance (#870, #871, #872, #873, #875, #878, #1715, #1716, #1717, #1718, #1724, #1725, #1733, #1735)

- **Versioned four-plane governance envelope & independent-consumer conformance (`#870`, `#871`, `#1733`, `#1735`)**: Introduces a transport-neutral `decapod.governance-envelope:v1` contract (`src/decapod/core/agent_interop.rs`, `assets/schemas/agent-interop-envelope-v1.schema.json`, `docs/conformance/governance-envelope-v1.md`) composing four independently versioned planes (`intent`, `authority`, `evidence`, `outcome`) with strict authority isolation (`imported_authority_granted = false`), replay/tenant/recipient fencing, delegation narrowing, decision-time 4-disposition projection (`admit`, `repair_required`, `authority_required`, `reject`), two-way dispatcher-vs-manifest-vs-session-guard drift detection, and observed-conformance receipts bound to binary SHA, source commit, schema/profile version, transport, accepted producer trust class, freshness TTL, and verified raw receipt bytes. Twenty-six pinned vectors (`tests/fixtures/agent_interop_vectors.v1.json`) — including summary-fiction rejection (claimed 64-hex digests without raw receipt bytes), tampered execution environments, stale commits/bases/leases, and process-vs-outcome integrity — execute across Decapod, an independent raw-JSON Rust verifier, and a standalone Python standard-library consumer (`tests/fixtures/agent_interop_reference_consumer.py`) with zero verdict or reason-class drift.
- **Bounded local stdio MCP & A2A adapters (`#872`, `#873`)**: Ships daemonless `decapod mcp {serve,schema,config}` (JSON-RPC 2.0 over JSONL and `Content-Length` stdio framing with frame/response caps, duplicate-key refusal, secret/hidden-rubric redaction, CLI/RPC gate parity on mutating tools, and conflict-safe host config merge/remove) and `decapod a2a {card,handoff}` (truthful Agent Card advertising only executable governance skills with separate core-A2A vs Decapod-extension conformance reporting, plus fail-closed handoff validation rejecting stale proof, contradictory ownership, or imported authority claims), updating `transport:mcp` and `transport:a2a` in `interop::builtin_manifest()` from `intentionally_not_used` to `implemented` while retaining honest `evidence.state = not_run`.
- **Offline capability/skill/manifest/composition/rule/overlap engines (`#875`, `#878`, `#1715`–`#1718`, `#1724`, `#1725`)**: Delivers a repo-native offline capability registry with license/provenance quarantine and cycle detection (`#1715`), deterministic token-budgeted skill discovery and A/B baseline evaluation (`#1716`), canonical manifest compilation (`AGENTS.md`/`CLAUDE.md`/`GEMINI.md`/`CODEX.md`) with source maps and policy-conflict detection (`#1717`), safe markdown fragment composition denying prompt injection, invisible Unicode smuggling, and unreviewed privilege escalation (`#1718`), conflict-safe harness packaging and an honest 6-host compatibility matrix (`#875`, keeping `live_host_verified = false` until external real-host runs exist), a machine-readable 8-domain coding-rule taxonomy/gap matrix with zero third-party product names (`#1724`), a canonical rule metadata/precedence evaluator supporting no-rule selection (`#1725`), and 6-state semantic task-scope overlap classification with separate task-local vs combined-integration proof (`#878`).

## Read-only observability projections and hardened authenticated loopback HTTP transport (#860, #874, #1712-#1714, #1719-#1720, #1723, #1727-#1728, #1730-#1732)

Provides strictly read-only, bounded, versioned observability projections (`decapod.observe.v1`) and hardens Decapod's optional authenticated HTTP RPC transport without introducing any UI, frontend state machine, telemetry database, or resident daemon (`INV-DAEMONLESS`):

- **Repository-bounded specs, governance, timeline, and live workspace projections (`#860`, `#1712`, `#1713`, `#1714`, `#1723`, `#1727`, `#1728`)**: Exposes structured, deterministic projections over existing canonical Git, `.decapod/managed/specs/*`, `.decapod/governance.json`, witnessed native path (`observed-path.json`), and read-only SQLite records (`decapod observe <specs|timeline|workspace|validation-plan|pr-manifest|context-provenance>` and read-only RPC ops `observe.*`). Double-read cross-store snapshots explicitly report non-atomicity and concurrent-edit inconsistencies (`SnapshotConsistency`), separate human-origin `original_intent` from agent-authored `refined_intent`, distinguish `Witnessed` vs `Declared` vs `RecordedFact` timeline provenance with tamper/missing-attempt detection, provide canonical `#860` workunit activity categories (`active`, `waiting`, `blocked`, `drifting`, `completed`, `abandoned`) with typed transition rules and a shared human/machine renderer, and tie bounded `SourceAnchor` file slices to exact SHA-256 hashes that turn stale immediately on edit.
- **Validation-plan applicability, prospective PR correspondence, and redacted context provenance (`#1730`, `#1731`, `#1732`)**: Surfaces applicable rules across all four authorities (`KernelInvariant`, `Constitution`, `ProjectOverride`, `TaskConstraints`), requirement decomposition coverage (catching dropped requirements such as `R3`), local vs joint/integration checks, global equality/inequality constraint-relation satisfiability (`A=B, B=C, A!=C`), prospective PR agent-intent vs published provider state correspondence and drift flags (never labeling auto-approved plans `human_approved`), and secret/prompt/reasoning-stripped context consultation provenance linked to canonical intent lineage.
- **Hardened authenticated HTTP RPC & strictly read-only loopback observability server (`#874`, `#1719`, `#1720`)**: Fixes `#874`'s reopened HTTP transport defects by binding `Idempotency-Key` to the canonical SHA-256 digest of `(method, path, query, op, body, repository_context, caller/session/tenant/repo headers, hashed token)`, refusing same-key conflicts (`409 idempotency_conflict`), bounding replay tables by both entry count and bytes with fail-closed capacity enforcement (`503`), reconciling uncertain outcomes (`409 unknown_outcome_reconcile_required`) instead of blind replay, and executing child RPC via `bounded_process::BoundedCommand::bounded_capture_with_stdin`. Adds `decapod observe serve` with constant-time Bearer auth, `--token-stdin`, loopback-only fail-closed binding, foreign `Origin`/`Host` rejection, tenant/repo/revocation checks, and strict refusal of all mutating operations (`403 read_only_enforced` / `405 method_not_allowed`).

## Obligation ledger, clarity/STE validation, escalation admissibility, offline historical exceptions, and opt-in formal obligations (#1083, #1084, #1093, #1097, #1365, #1468, #1569, #1691, #1726, #1729, #1761, #1762, #1768, #1907; Refs #1095, #1772, #1774, #1796)

- **Escalation admissibility in canonical entrypoints and embedded constitution (`#1691`)**: Aligns `src/decapod/core/assets.rs` (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`) and `assets/constitution.json` (all 16 routing-pass sites and `interfaces/PROCEDURAL_NORMS`) so freshly initialized agents investigate ordinary uncertainty locally via bounded reflection (`decapod govern plan reflect`) and escalate to a human only when escalation admission confirms irreducible ambiguity, conflicting requirements, or missing authority.
- **Opt-in accepted-policy `governance.main_merge = true` (`#1468`)**: Supports explicit human-authored `governance.main_merge = true` in `.decapod/config.toml` while keeping the default `false` (omitted when serialized), rejecting candidate-branch self-authorization (`POLICY_SELF_AUTHORIZATION_REJECTED`), and failing closed on target or candidate movement after validation.
- **Offline verifiable historical-exception authority and semantic governance integrity (`#1569`, `#1093`)**: Replaces hardcoded `"exception_authorized": false` in `src/decapod/core/governance_document.rs` with offline Ed25519 verification against accepted-base `.decapod/historical-exception-signers.json` while strictly preserving `history_proven = false` for all exceptions, and enforces semantic `plan`/`claims` integrity checks (`todo_ids`, substantive intent/purpose, executable `proof_hooks`, governing `authority.source_issue`, and whitespace/timestamp theater-diff detection).
- **Derived obligation ledger, stagnation detection, outcome claims, 4D completion, canonical approvals, trusted grader, root conservation, clarity/STE validator, and opt-in formal obligations**: Adds `src/decapod/core/obligation_ledger.rs`, `src/decapod/core/artifact_clarity.rs` (`decapod validate --clarity --profile ste-lite|ste-strict|custom`, explicitly disclaiming formal ASD-STE100 certification), and `src/decapod/core/formal_obligations.rs` (disabled by default; Lean/Kani/Verus transcript & hole verification plus finite-capacity conservation state machine), alongside deterministic offline benchmark/telemetry harnesses referencing `#1095`, `#1772`, `#1774`, and `#1796` whose live paired real-agent or maintainer reviews remain external.

## Maintenance RBAC extensions, non-empty legacy TODO recovery, read-only analysis, and workspace/pre-build diagnostics (#1568, #1657, #1279, #1071, #1064, #1047)

- **Project-opted local database maintenance RBAC completion (`Refs #1568`)**: Extends `[governance.db_maintenance]` (and equivalent single-source top-level `[maintenance]` shorthand, failing closed with `AMBIGUOUS_MAINTENANCE_POLICY` when both are configured) with bounded non-destructive `db.wal.checkpoint` (`PRAGMA wal_checkpoint(PASSIVE)` under explicit allowlisting) and operator-ergonomic CLI aliases (`diagnose`, `lock-inspect`, `integrity-check`, `wal-checkpoint`) routed through the centralized RBAC gate, backed by regression tests for `BACKEND_MISMATCH`, `db.backup` mutator-retry idempotency, and unrelated-datastore lock isolation. Cloud delegated maintenance remains gated on Propodus `#88` and is not claimed here.
- **Explicit non-destructive recovery for non-empty legacy TODO stores (`#1657`)**: Extends `decapod todo journal reconcile-legacy` beyond zero-byte/byte-identical retirement to inspect non-empty legacy `todo.db` snapshots (`logically_equivalent` vs `divergent` with `legacy_only_task_ids` and `conflicting_task_ids`), export deterministic JSON bundles (`--export <PATH>`), explicitly quarantine any reviewed legacy store (`--quarantine --expected-review <SHA>`), and opt-in import only missing non-conflicting legacy tasks into canonical `decapod.db` with verified task-journal checkpoints (`--import-missing --expected-review <SHA>`), failing closed (`LEGACY_TODO_CONFLICT_BLOCKED`) on any conflict while preserving `#1683`'s inert zero-byte behavior.
- **Lower-level zero-mutation read-only analysis mode (`#1279`)**: Introduces `OperationClass::AnalyzeReadOnly` and `decapod analyze [--read-only] [--format text|json] [--max-files N] [--max-bytes N] [--timeout-ms N] [--draft-spec]` dispatched before startup migrations, sessions, or storage locks. Guarantees zero repository/Git/SQLite mutations, bounded traversal with symlink/sensitive-file exclusion, untrusted instruction prompt-safety scanning, strict fact-vs-draft-inference separation, and non-blocking governance observations.
- **Workspace effective-state diagnostic & publication planning (`#1071`, `#1064`)**: Exposes `decapod workspace effective-state --format json` (aliasing `workspace diagnose`) with top-level `dirty_files` and ordered `next_actions`, and extends `decapod workspace publish` with `--pr <N>`, `--branch <NAME>`, `--mode full|governance-only`, and zero-mutation `--dry-run` planning with explicit `REMOTE_BRANCH_DIVERGED` decision gates.
- **Local pre-build structural validation (`Refs #1047`)**: Adds `decapod validate --pre-build [--format text|json]` to catch missing/malformed `.decapod/config.toml`, `.decapod/governance.json`, living specs, agent entrypoints, and feature-branch material spec drift before build/test cost while always reporting `scope=pre_build` and `publication_ready=false` (CI workflow edits remain outside this PR).

## Multi-organization Cloud parity (#1895) and organization constitution overlays (#877)

- **Multi-organization Cloud parity without local SQLite fallback (`#1895`)**: Proves through an explicit versioned operation and evidence parity matrix (`decapod.cloud-parity-matrix.v1` / `decapod.cloud-parity-report.v1`) and a 2-organization / 2-database / 2-repo-per-org / 2-human integration harness (`tests/cloud_tenancy_parity_1895.rs`) that `backend = "cloud"` preserves Decapod logical semantics (ordered task/event/CAS claims, cross-repo `operation_id` replay rejection, stale `task_revision` rejection, commit-and-policy-bound evidence capture, and `#215` separation of org-admin views from paid per-repo seats) across organization switches, mid-session seat revocation, and network cuts without exposing physical database identifiers to Decapod or creating `.decapod/data/decapod.db`. Blanket Cloud parity is never claimed: unsupported Cloud operations (`todo.lease.renew`, `todo.claim.shared`, `todo.edit`, `todo.comment`, `todo.handoff`, `todo.archive`, `todo.transfer.export_import`, `todo.journal.reconcile_legacy`, `qa.verify.commit`, `data.database.maintenance`) are explicitly enumerated and fail closed (`CLOUD_LEASE_RENEW_UNSUPPORTED`, etc.) rather than falling back to SQLite.
- **Organization constitution overlays with explicit 4-layer precedence (`#877`)**: Establishes a deterministic, inspectable governance hierarchy linking Decapod's binary-embedded doctrine (`binary_embedded`, layer 1), organization-level policy (`organization_overlay`, layer 2, loaded from `[context.organization_overlay]` or imported cache `.decapod/managed/organization-overlay.json`), repository-local `.decapod/OVERRIDE.md` (`repository_project_override`, layer 3), and non-authoritative task context projection (`task_context_projection`, layer 4). Organizations can classify controls as `overridable`, `extend_only`, or `non_overridable`, enforce `shared` vs `organization_private` visibility, verify SHA-256 digests and Ed25519 signatures, support signed offline bundles, and fail closed when repository overrides or candidate config changes attempt to weaken or bypass higher-precedence controls.

## First-class Decapod Cloud onboarding & administrative CLI/RPC over Dactyl 0.18.0 (#1896, #1836, #1835, #1877)

Extends `decapod cloud` and JSON RPC with first-class organization, member/seat, invitation, OAuth provider identity, and billing control-plane operations strictly over `dactyl_db::AccountOperation::{Register, Status, Manage, Portal}` without touching local SQLite or waiting on an unreleased `dactyl-db` version:

- **Orthogonal org-admin vs paid-repo-seat visibility (`#215`, `#1896`)**: `decapod cloud orgs` / `cloud.orgs` list verified organizations (`organization_id`, `cloud_org_id`, `slug`, `admin`, `paid_repo_count`, `paid_repo_seat_assigned`, `org_admin_without_paid_seat`) and explicitly surface that organization governance privileges grant zero repository data access without an assigned paid repository seat.
- **Full organization custody, invite, identity, and billing control (`#1877`, `#1835`, `#1836`)**: Exposes `decapod cloud members` (`list`, `assign`, `revoke-seat`, `revoke-member`, `transfer-ownership`, `project-settings`), `decapod cloud invites` (`list`, `create`, `cancel`, `accept`), `decapod cloud identity` (`prepare-link`, `confirm-link`, `resolve-quarantine`, `revoke-link`), and `decapod cloud billing` (`portal`, `limits`), plus advancing `#1836` in `cloud_client::status_live` and `cloud_admin::billing` so `overage_cap_exhausted` sets `spend_cap_warning = true` and `CloudResponseMetadata` deprecation/sunset/diagnostic headers propagate cleanly.
- **Fail-closed secret custody, URL validation & non-retry diagnostics**: Enforces stdin-only one-time secrets (`--secret-stdin` CLI flag, zero secret CLI argv flags, `--stdin`-only JSON for RPC secret operations, `RedactedSecret` zeroization + `[REDACTED]` `Debug`/`Display`/trace/error handling), strict `https://` zero-credential portal URL validation, typed AAL2 `mfa_step_up_required` (`MfaRequired`) diagnostics, and single-send `outcome_unknown` (`OutcomeUnknown`) surfacing on post-send mutation uncertainty without `.decapod/data/decapod.db` creation.

## Narrowing effective operation grants and agent guidance hygiene (#1905, #1893)

- **Monotonically narrowing effective operation grants (`#1905`)**: Ensures every governed operation evaluates a deterministic, non-persisted `EffectiveOperationGrant` (`decapod.effective-grant.v1`) formed by intersecting accepted repository policy, server-verified Cloud access (`VerifiedCloudScope`), actor trust and active task custody, live scoped policy approvals, parent-to-child delegation bounds, and exact operation/parameter/path/resource/prestate bindings. Authority can only narrow across delegation: child requests, copied parent grants, candidate-branch policy edits, forged approval tokens, or `PlanState::Approved` can never widen scope, override explicit denials, or bypass human approval or cumulative shared-parent budget accounting across sibling subtasks. Request admission (`GrantDecision`) remains distinct from observed consequence (`ExecutionOutcomeKind::DecapodMediatedApplied` vs `WitnessedExternal`).
- **Agent-facing guidance hygiene (`#1893`)**: Removes maintainer-only development entrypoint-version-drift override settings from agent-facing managed specs, CLI help, embedded docs, and generated context capsules so agents continue treating managed entrypoints as tool-managed while keeping internal `.decapod/config.toml` validation and default drift rejection in `src/decapod/core/entrypoint_integrity/history.rs` intact.

## Composed service capability contract drift detection (#1906)

Makes cross-service capability contracts independently inspectable before governed admission so agents never rely on stale prose, guessed transports, self-reported badges, or HTTP 200-shaped client responses:

- **Focused `Decapod -> Dactyl -> Propodus` contract slice**: Models authorized Cloud task claim + readback (`cloud.task.claim_and_readback.v1`) as a versioned repo-native contract (`decapod.capability-contract.v1`) binding producer, consumer, owner, accepted source revision, input/output/error schemas, transport binding, auth scope, preconditions, side effects, idempotency, uncertain-outcome rules, dependencies, required negative cases, and evidence provenance (`src/decapod/core/capability_contract.rs`, `assets/schemas/capability-contract.schema.json`).
- **Four explicit composite consequence states**: Separates `prepared` (eligible, no effect yet), `observed` (owner poststate + independent readback confirmed), `held` (containment with `goal_completed = false` on prestate drift, shared-capacity collision, pending async work, severed ack, or blocked blind replay), and `compensated` (supported corrective operation verified with original fault retained in historical evidence).
- **Local offline repository isolation**: Repositories without Cloud binding (`backend = "local"`) evaluate offline contracts (`local.task.offline.v1`) with zero Cloud or network dependency (`local_offline_usable = true`), reporting Cloud-only contracts as `unsupported` without impairing local governance or backlog workflows.

## Operational reliability fixes: snapshot policy precheck, custody-preserving heartbeat, shared tool measurement, and Podman fixture isolation (#1881, #1837, #1884, #1838)

Integrates four targeted operational and CI-stability fixes on `v0.160.0` (`295f0af39`):

- **Container snapshot policy precheck & private staging (#1881)**: `decapod workspace ensure --container` validates canonical `db.backup` maintenance authorization before invoking container image builds (`WORKSPACE_CONTAINER_SNAPSHOT_DENIED` pending workspace when denied) and stages authorized backup snapshots under mode-`700` `.decapod/backups/container-store.XXXXXX` instead of `target/`.
- **Custody-preserving lease heartbeat (#1837)**: Decouples same-holder task lease deadline extension (`decapod todo renew --heartbeat`, `DECAPOD_VALIDATE_LEASE_TTL=renew`) from `lease_generation` rotation so long validation runs extend active deadlines without invalidating pre-existing workunit execution custody bindings (`capture_execution_custody_binding`). Plain `decapod todo renew` without `--heartbeat` retains custody-rotating semantics, and Cloud workspaces preserve `CLOUD_LEASE_RENEW_UNSUPPORTED`.
- **Bounded repeated-toolchain freshness measurement (#1884)**: Reuses per-path cryptographic measurements across multiple checks within a single `native_proof::capture_readonly_identity` freshness pass so multi-check repositories stay within strict byte budgets while preserving full check identity digests, deadlines, and cancellation checks.
- **Podman fixture writer isolation (`Refs #1838`)**: Isolates executable fixture creation in `podman_machine_start_captures_output_without_reading_terminal_input` to a waited child `/bin/sh` process so parallel test forks cannot inherit writable descriptors (`ETXTBSY`).

## Portable repository policy transition approvals and deployment-target admission (#1833, #1832)

Extends `repo.pr-readiness.v1` governed policy transitions so reviewed source-inventory and command-contract upgrades verify across local checkouts, fresh CI clones (`ci_local`), and Decapod Cloud (`dactyl-db`), while closing target-map self-authorization and incomplete target-proof diagnostics:

- **Portable CI & Cloud transition custody (#1833)**: Keeps `.decapod/data/policy.db` gitignored while admitting exact `(accepted_base_sha, candidate_head_sha, accepted_sources_digest, candidate_sources_digest, accepted_commands_digest, candidate_commands_digest)` transitions through either (1) maintainer Ed25519 signatures (`DECAPOD_REPO_TRANSITION_APPROVAL`) verified exclusively against `.decapod/repository-policy-signers.json` committed on the accepted base commit, or (2) authenticated Cloud `propodus_governance_v1` decisions (`DECAPOD_REPO_TRANSITION_DECISION_ID`) bound to the routed project, current authority generation, base/candidate commits, and exact candidate tree. Also enables toolchain upgrades that change source-inventory digests on unchanged files to be cleanly reviewed and approved across local and `ci_local` verification without permitting candidate-committed files to self-authorize.
- **Unified deployment-target & platform transitions (#1832)**: Consolidates platform-key validation helpers, requires an exact `repo.pr-readiness.v1` policy transition approval for any change to `RepositoryContract.targets` (including additions and `shared_inputs` edits), and emits `TARGET_SCOPED_PROOF_REJECTED` with unscoped `decapod validate` guidance when `workspace publish` or `qa verify` finds only target-scoped proof for `HEAD`.
- **v0.160.0 source inventory alignment**: Reconciles `.decapod/config.toml` `[proof.required_profile].reviewed_sources_digest` to `sha256:96d47fcfe781090fd7945ddb1e42a9b82ec8e7cf6498c2323d364d4a3c512975` for the `v0.160.0` `Cargo.toml`/`Cargo.lock` release metadata without relaxing `decapod.pr-readiness.v1` (`REQUIRED_PROFILE_DOWNGRADE` remains unconditionally blocked).

## Cloud Wave 2: quota/spend-cap visibility, cross-platform DPoP device custody, and SQLite-free Cloud workspaces (#1836, #1835, #1886)

Completes Decapod Cloud operational parity across error taxonomy, device lifecycle,
and workspace/validation workflows while preserving Decapod Local isolation:

- **Quota, spend-cap & provider status mapping + live policy inspection (#1836)**:
  Distinguishes `quota_exceeded`, `overage_cap_exhausted`, and `provider_disabled`
  from generic availability failures in `cloud_client` and surfaces authenticated
  included-usage and spend-cap state via `decapod cloud status --live`
  (`AccountOperation::Status` with `operation = "resource_limits"`).
- **Cross-platform DPoP keystore, signed revoke & device inventory (#1835)**:
  Attaches the enrolled Ed25519 DPoP proof signer during `decapod cloud revoke`
  (`--session-logout` DPoP session logout vs management device revocation),
  abstracts OS keystore backends across macOS Keychain, Linux Secret Service
  (`secret-tool`), and Windows Credential Manager with strict mode-`0600` private
  file fallback, exposes non-secret custody inventory via
  `decapod cloud devices [--live]`, and forwards redacted
  `Deprecation`/`Sunset`/`Decapod-Cloud-*` diagnostic warnings from
  `CloudResponseMetadata`.
- **SQLite-free Cloud workspace provisioning & validation (#1886)**: Keeps
  `decapod workspace ensure`, `decapod validate`, container isolation
  (`HostContainerSignerServer` + `HostCloudRelayHandler`), and governed plan
  checks usable when accepted repositories select `backend = "cloud"`, binding
  hosted task custody (`custody_bind_or_reconcile`) and enforcing fail-closed
  boundaries without creating, reading, or mutating `.decapod/data/decapod.db`.

## Pay-and-use Cloud onboarding and org-scoped project routing (#1877, #1896)

Decapod Cloud enables a streamlined "select Cloud, sign in, pay, and use" flow without requiring a mandatory Admin setup wizard before repository enrollment:

- **Direct repository enrollment via pricing URL (#1896)**: When a repository has not yet been subscribed (`payment_required` or `entitlement_required` / seat-required variants), Decapod surfaces `https://decapodlabs.ai/pricing?repo=<RFC3986-encoded-owner%2Frepo>` (falling back to `https://decapodlabs.ai/pricing` when no valid `<owner>/<repo>` slug is known) across CLI diagnostics, setup summaries, and JSON `enrollment_url` fields while preserving any active authenticated session. Once checkout succeeds and `backend_authorized = true` with `status = "active"`, governed operations resume automatically without an Admin setup wizard.
- **Explicit non-error-loop onboarding states (#1896)**: `pending_fulfillment` / `payment_pending` preserves the saved session and instructs callers to retry rather than restarting sign-in; `admin_approval_required` distinguishes organization admin privileges from an assigned paid repository seat; `organization_already_enrolled` surfaces the immutable Cloud organization identifier so callers ask an existing administrator for an invite or seat rather than purchasing a duplicate subscription.
- **Account auto-registration & organization disambiguation (#1877)**: `decapod cloud projects` / `project` operations register unregistered authenticated accounts (`registration_required`) via one-time account registration, surface `provider_link_stepup_required` explicitly when provider step-up is needed, and support `--org` on `cloud project use|create` to disambiguate duplicate project names across organizations.
- **Zero silent SQLite fallback**: Cloud init (both initial and refresh paths) and Cloud onboarding blocks never create or fall back to `.decapod/data/decapod.db`.

## Applicable context and verifiable outcomes

Decapod keeps the global Constitution and repository decisions durable. An agent requests a bounded projection for the current task. Explicit policy and current intent determine authority, while provenance distinguishes guidance, replaced decisions, and observed execution. The pilot records retain failed attempts and distinguish a functional result from admitted completion. (#1772, #1774, #657, #880, #1095, #879)

## Reporting claims and current proof (#1726, #1735)

Decapod remains the repo-native governance kernel; consumers must distinguish
reported outcomes from its canonical current validation and admission decisions.
Official0.148.11 reproduced a reporting false accept: `interop.project` returned
`proven` and publication-ready from fabricated pass/head/digest fields, even when
the caller supplied its own matching verifier and rule labels. No validation or
actual publication occurred. Pure report projection must instead retain the
reported status while refusing current proof, explain the missing canonical
authority, preserve negative/stale diagnostics, and permit ordinary operation.
This correction adds no validator, report generator or receipt store.

A second actual control showed approval formatting claiming that policy had
recorded a caller-supplied boolean despite no policy operation. All pure
projection inputs must be explicitly caller-owned and not canonically verified.
Reported approval/operation statuses remain display data; their formatting
cannot authenticate a principal, grant or observed effect.

## Single-header docs book layout and viewport page spacing (#1849)

The public documentation book (`docs/book/src/index.md` and `docs/book/src/custom.css`) maintains the shared mdBook navigation bar as the single site header across all pages and viewports:

- Removes the duplicate Welcome-page `.decapod-docs-brand` header strip and its theme-specific `.decapod-docs-brand` CSS overrides so navigation remains unified in the shared `#menu-bar`.
- Increases top content spacing (`#content main`) and aligns the right reading rail (`.decapod-reading-rail`) padding (`clamp(44px, 4.8vw, 80px)` on desktop, `47px` on tablet, `37px` on mobile) for balanced layout breathing room across viewports.
- This layout fix modifies human-facing mdBook content and stylesheet rules only; it introduces no runtime, CLI, RPC, schema, or security-boundary changes.

## Agent-agnostic, daemonless kernel application positioning in the docs book (#1847)

The public documentation book (`docs/book/src/index.md`, `docs/book/src/introduction.md`, and `docs/book/src/mental-model.md`) explicitly frames Decapod as an **agent-agnostic, daemonless metacognitive governance kernel application** rather than an agent harness, prompt framework, or background daemon:

- Coding agents across harnesses (Codex, Claude Code, Cursor, Antigravity, and other compatible tools) invoke Decapod on demand through its CLI and structured RPC (`decapod rpc`) interface whenever work crosses an orientation, task-custody, workspace-isolation, boundary, or exact-commit validation gate.
- Each invocation terminates cleanly without leaving a resident background daemon (`INV-DAEMONLESS`), while the repository (`.decapod/` and Git history) preserves durable governance state, intent, constraints, and proof across agents, models, processes, and sessions.
- This clarification updates human-facing documentation prose only; it introduces no runtime, CLI, RPC, schema, or security-boundary changes.

## Cloud control-plane, Dactyl 0.18.0 adoption, and Decapod Local/Cloud unification (#1809, #1808, #1769, #1667, #1777, #1778, #1590, #1033, #1034, #1038, #1040, #1066, #1158, #1369, #1376, #1377, #1380)

Decapod adopts published registry crate `dactyl-db = "=0.18.0"` (SHA-256
`6c26eaf28272a50517d7fe300b56940ac03627477b48579293b231c33de905b4`, preserving
`quinn-proto >= 0.11.19` and synchronized `Cargo.lock` + Bazel `MODULE.bazel.lock`)
without path or Git overrides, and unifies all user- and agent-facing CLI,
capabilities, embedded docs, and human book documentation around **Decapod Local**
(`local`, free, offline, no account required) and **Decapod Cloud** (`cloud`,
account required):

- **Decapod Local/Cloud branding & docs (#1808, #1769)**: Retires the legacy
  Vercel preview URL default so unconfigured explicit `neon`/`supabase`
  datastores fail closed with `DECAPOD_CLOUD_API_URL` guidance. Introduces
  canonical `DECAPOD_CLOUD_*` env vars while retaining `DECAPOD_PROPODUS_API_URL`
  as a backwards-compatible alias emitting structured `decapod.deprecation.v1`
  notices, recognizes `decapod.cloud.store` (`v1`) envelopes and `Decapod-Cloud-*`
  diagnostic headers, and adds a responsive **Decapod Local** vs **Decapod Cloud**
  offerings section on `docs/book/src/index.md` linking to
  `https://decapodlabs.github.io/offerings.html` without public pricing or
  checkout routes.
- **Mixed-worktree routing & inline cloud parity (#1777, #1034, #1158)**: CLI
  and inline todo helpers resolve backend selection (`local` vs `cloud`) and
  canonical repository identity strictly from the invoking worktree rather than
  falling back to the root checkout's SQLite store in either direction
  (local-root/cloud-worktree or cloud-root/local-worktree), while honoring
  `#1776` accepted-cloud fail-closed enforcement against unaccepted local downgrades.
- **Device-bound DPoP custody & container signer broker (#1778, #1033, #1040, #1066)**:
  Dedicated per-origin/per-repository Ed25519 device keys are persisted outside
  Git (OS Keychain where available, otherwise mode-0600 `O_NOFOLLOW` external
  private file), wired into `dactyl-db 0.18.0` `RequestProofSigner` (RFC 9449
  `DPoP`) and `AccountOperation::{DeviceChallenge, DeviceEnroll, DeviceStepUp, DeviceRevoke}`,
  plus `decapod cloud logout|revoke` and a bounded host-side Unix-socket
  container request-signer broker (`[workspace.credentials]`) so container
  workspaces never receive private keys or raw bearer/refresh secrets.
- **Repository access tiers & owner repair (#1590)**: Local `db.recover`
  requires merged canonical `owner_repair_enabled = true` and RBAC `owner`
  authority; cloud repair queries `propodus_repository_access_v1` (`Read` +
  audited `Write`) via `CloudConnector::control_request` and executes
  `owner_repair_v1` atomically via `DactylBridge::atomic` with zero local
  SQLite fallback.
- **Hosted lease fencing & 5-state proof acceptance (#1809, #1038)**: Removes
  the `RESOURCE_CUSTODY_PROFILE_UNSUPPORTED` placeholder in favor of hosted
  exclusive lease fencing/renewal/release and wires `propodus_proof_acceptance_v1`
  / `propodus_proof_acceptance_get_v1` (`captured -> independently_verified ->
  currently_admissible -> published -> historically_accepted`) with safe
  `outcome_unknown` reconciliation and distinct `403`/`413`/`429` error types.
  Offline/loopback and local PG17 + PostgREST runs prove client wire and native
  database contracts without claiming hosted production acceptance or unrun Nix
  builds on hosts where `nix` is absent.

## Accepted release12 continuity

The accepted target advanced again to `7bd0a915` (0.148.12), which changes only the root package versions and changelog after9c. The prior9c merge remains a real parent with its own checkpoint; this release integration gets a new native checkpoint. All105 verification-source inputs were independently remeasured: Cargo.toml/Cargo.lock version bytes changed and103 remained identical. Required helpers, graph, commands and toolchain remain unchanged. Official session acquire installed a private0.148.12 controller (SHA256 `1fb9e592076c937f0be049f2329b287e22f2e6a346b8f351ec863bfc92a6d7d3`) and restored the temporary config opt-in; old/shared binaries remain intact. Native projection refresh does not transfer earlier Actions success or establish current admission.

## Current accepted-target integration

The active currentness task integrates accepted master `9c7e6cff` through a real two-parent merge after the external acceptance of PR1791. Its strict JSON source, test compile inputs and authored contracts are retained alongside this task's current proof obligations. Earlier352-based source results remain historical; the combined candidate requires new execution against9c. The native active journal stays with this task; Git preserves both parents and all accepted history. No merge admission is inferred from the external ref update.

## Accepted interoperability workstream context

## Unambiguous client requirements

Interop discovery must not silently erase a caller's required semantics.
Malformed JSON and duplicate decoded keys are refused before RPC startup on
both stdin and flag-parameter routes. Ordinary unique-key requests continue.
The existing unique-key decoder is reused from release-manifest validation;
focused cross-language parsing controls make no new conformance-receipt,
independent-executor, authority or publication claim.

This follow-up starts from accepted release `352d8929` (0.148.11), after
PR #1787 was merged by another actor while the parser extension was prepared.
The earlier unaccepted source and checkpoints remain in their original Git
history. This new governed task reauthors only the reviewed duplicate-key
correction. All 105 verification-source inputs were independently measured;
only root package versions in Cargo.toml/Cargo.lock changed from 0.148.10.
The remaining 103, workflow graph and declared toolchain are unchanged.
Source-inventory reconciliation is not execution or publication proof.

The first Actions evaluation built the candidate as 0.148.11 and passed its
191 project checks, then correctly refused release-projection drift: the
managed Docker header and manifest still described controller 0.148.10.
The official session updater installed a private 0.148.11 controller; native
refresh/project-check now owns those regenerated release surfaces. The
configured proof graph is unchanged. Host-only container and shared-task
proof blockers remain separate from portable source-CI execution and prevent
any claim of native admission. Metadata repair is not a passing runtime test.

## Checkpoint history recovery

This fresh governed workstream preserves PR #1788 and immutable source
`d53835ad2ee573996edcc31ef1ce2ef577a9a7cc`. Exact native inspection relative
to current accepted `352d8929` found one missing checkpoint, after the agent
committed a release merge before its asynchronous checkpoint completed. Eight
earlier authored commits passed that same inspection. The native assessment
of the older original baseline is retained separately with its complete
findings. Neither assessment is relabelled as a passing history.

After the present-time recovery archive was committed, the native resolver
accepted only its current archive/reauthoring disposition. The original gap
remains historical and unproven. Official 0.148.11 refreshes the current managed
Docker pin and manifest release metadata; its installation used the supported
session updater in a private location. Shared-host prerequisites are not
publication proof, and fresh applicable Actions execution is still required.

The source branch and failures remain preserved. This task reauthors only
reviewed workunit code, meaningful execution tests, source inventory and
semantic prose from the accepted target, with a present-time native history
recovery observation. It imports no prior governance, custody, success or
publication authority. A late checkpoint cannot repair the old commit; fresh
current checkpoints and independent execution must establish this candidate.

## Accepted release source review

This currentness workstream starts from accepted `352d8929` (0.148.11).
The preserved original branch integrated that release through a real
two-parent merge. All 105 verification-source inputs were
independently measured, including declared symlink target bytes and their
separately inventoried regular target. Only the root package versions in
Cargo.toml/Cargo.lock changed from 0.148.10; the remaining 103, required
workflow/executor graph and declared toolchain are unchanged. Reconciliation
retains the full configured proof policy and does not establish execution.

## Observed proof remains current only within its execution contract

A genuine prior success must remain inspectable as history while a newer full
not-ready judgment withdraws current workunit verification. Safe repair must
remain available: fresh complete proof for the exact current task and renewed
custody can restore VERIFIED. This correction uses the existing validation
history and workunit journal; it adds no alternative proof producer. The CLI
regression executes real required Python checks and an explicitly declared
external failure control. It proves bounded currentness and recovery, without
claiming complete external-input closure, forge publication admission, or an
independent agent/host.

## Actual-boundary workunit proof controls (#1660, #1735)

The combined candidate incorporates accepted release `34f837d4` (0.148.10).
All 105 verification-source inputs were independently remeasured: only the
root package versions in Cargo.toml and Cargo.lock changed from 0.148.9;
the remaining 103 inputs, workflows, required graph and toolchain are intact.
The reviewed inventory is reconciled accordingly. A scoped 0.148.10 controller,
installed through the official session updater, owns current projection refresh
and validation. Its actual binary digest is retained separately from candidate
evidence. Controller installation and release integration are not test proof.

The ordinary recovery path must retain the workunit's genuine task-bound
context capsule and policy lineage. The source-file counterexample prepares
that capsule through the public query and attach-state commands before
requesting proof, so missing context cannot substitute for the producer test.
Full validation uses its current runtime observation while the workunit is
CLAIMED; it does not require a prior VERIFIED projection. A generic terminal
rule refusal is not evidence of a circular proof dependency.

An agent-declared passing result and a real source file's digest must remain
diagnostic declarations. The existing canonical full-validation producer owns
VERIFIED admission. The campaign's actual-binary control reaches an admitted
task worktree and current execution checkpoint without gate-skip variables;
recording a source-file pass succeeds, while VERIFIED is refused without the
canonical producer record. The journal retains the declaration and CLAIMED
status. This confirms the bounded guard, not the issue's entire proof matrix.
Fresh trusted proof, split-store recovery, replay and publication remain
separate acceptance obligations.

## Autonomous safe config recovery and privilege custody (#1771, #1776)

The cloud boundary suite treats embedded schema discovery as file-only recovery,
including CLI and RPC reads. `tests/common/cloud_managed_scenarios.rs` compares
the complete project and private machine file inventories before and after each
read, and requires zero HTTP requests. Unsupported operational `store.query`
still exercises the cloud startup guard and must refuse local SQLite fallback;
schema availability does not authorize operational persistence.

First adoption on a verified accepted Git tree that predates repository policy
uses the compiled global approval defaults for ordinary operations. The resolver
confirms absence in that exact accepted tree, never an older ref or candidate
fallback. Candidate RBAC, shared-claim and maintenance grants remain denied.
Failure to read or verify accepted policy remains an error. Test fixtures must
establish their accepted baseline before executing candidate-branch operations.

PR #1779 previously used an explicit user exception for draft creation before
full validation on 2026-11-17. That historical exception does not authorize
another workstream, establish current admission or grant merge authority.

Agents must be able to discover the embedded configuration contract even when
their proposal is malformed, repair it in governed isolation, and resume
ordinary work. They cannot use schema validity, a repinned candidate policy,
or a changed base selector to acquire new exceptional authority. This change
reuses existing parser, branch-safe maintenance policy and publication owners.
It preserves accepted-policy rotation and revocation without repetitive human
confirmation. Real-host activation (#880), unified diagnostic (#1071), and
real-forge current admission (#1763) remain separate executable acceptance
obligations; parser/RBAC regression results cannot stand in for those results.

The proof-source inventory is reconciled against its last reviewed source
`edbfc00d`: only the package version in `Cargo.toml` and `Cargo.lock` advanced
from 0.148.7 to 0.148.9. The candidate preserves every workflow, command,
coverage obligation and configured execution provider while acknowledging
those release metadata bytes. Reconciliation does not establish test success.

## Truthful conformance discovery (#871, #1735)

Compatibility discovery must preserve required semantics at the parser boundary.
Discovery also reports the existing session requirements for context bundle
export/import, mentor obligations and assurance evaluation. Automatic session
acquisition does not make an operation session-free. Every RPC descriptor is
checked against the existing entry guards; read-only database inspection retains
its earlier bounded session-free route. No enforcement permission is changed.

The official 0.148.10 counterexample refused a valid unsupported extension but
accepted its trailing-comma flag form after silently replacing the parameters
with an empty object. Flag parameters now fail on invalid JSON before startup;
omitted parameters still mean an empty object. Ordinary supported negotiation
and valid unsupported-extension refusal remain available. This is an input
interpretation correction, not authority or executed-conformance attestation.

The combined candidate incorporates accepted release `34f837d4` (0.148.10).
All 105 verification-source inputs were independently remeasured: only the
root package versions in Cargo.toml and Cargo.lock changed from 0.148.9;
the remaining 103 inputs, workflows, required graph and toolchain are intact.
The reviewed inventory is reconciled accordingly. A scoped 0.148.10 controller,
installed through the official session updater, owns current projection refresh
and validation. Its actual binary digest is retained separately from candidate
evidence. Controller installation and release integration are not test proof.

The current RPC surface must also advertise `intent.reconcile`, `state.resolve`
and `state.diff`. The real entry boundary rejects unregistered operation names
with `unknown_op` before project/session startup. Registration and metadata
come from one declaration in the existing interop catalog; registration grants
no authority and preserves every registered operation's own gates. This bounds
undiscoverable additions without claiming an authenticated conformance producer.

The source-inventory review compared all 105 discovered inputs against the last
accepted review `edbfc00d`. Only the root package version in Cargo.toml and
Cargo.lock changed, from 0.148.7 to 0.148.9. The reviewed digest acknowledges
those release inputs; workflows, helpers, toolchains and required coverage are
unchanged. This review is not evidence that any required check executed.

Harnesses may discover implemented operations and their source test coverage
without an execution claim. The built-in interoperability manifest reports
`not_run` even where a registered conformance test and source location exist.
`core::interop::validate_manifest` rejects declared `verified` and `failed`
results with `unobserved_conformance`: the current manifest format supplies no
authenticated producer receipt. Ordinary negotiation remains available.
This closes the static-label counterexample only. Current binary-bound observed
conformance, independent consumers and the rest of the campaign remain required
before #871 or #1735 can be considered complete.

## Complete scoped source currency (#1753)

The current follow-up also repairs the source-version policy's currency boundary.
Canonical source headers explicitly permitted by config must not be forced into
a version-only rewrite by another gate. The exact canonical repository and real
source lineage remain mandatory; generated manifest/Docker provenance and all
execution checks remain current. No user edits of managed entrypoints are used.

## Post-integration proof boundary

The implementation was accepted externally in merge 41e7e152 with the exact
c35eb608 Git tree, then released as 0.148.7 at 9d1aed27. That forge transition
does not turn the stale prior native validation into admission. The current
proposal must validate its own head against the newly accepted base;
runtime changes are limited to the scoped currency correction above; required
checks remain enforced. Strict live
acceptance 07 additionally repeats the complete sequence on evaluating release
0.148.7; its receipts retain their own exact controller and fixture subjects. The release-only Cargo.toml/Cargo.lock version changes require a
reviewed source-inventory update; no workflow, command or coverage is removed. See docs/publication-admission-acceptance.md for exact identities.

## Current dependency policy (#1755)

A current required dependency failure reopens delivery even after historical
readiness passed. Decapod replaces the unmaintained `chrono` dependency with
`time`, without an advisory exception. Fresh source and live-forge proof must
cover this candidate before delivery issues are closed. The reviewed source
inventory changes only for Cargo.toml, Cargo.lock and MODULE.bazel.lock; accepted
commands, workflow adapters, requiredness and coverage remain intact.

During development of Decapod itself, an explicitly configured internal policy
can separate entrypoint release-version churn from the source package version.
Its scope is the exact canonical Decapod repository and source lineage; valid
canonical template bytes and fingerprints remain mandatory. It does not renew
historical execution evidence or weaken exact-artifact publication proof.

## Measured strict live acceptance

The current real GitHub acceptance uses the repaired timestamp dependency and
requires actual source-policy rejection, excluding a timeout as proof. Its
immutable receipts, exact source/head/base identities, quarantine and stale-target
controls are recorded in docs/publication-admission-acceptance.md. The final
source delivery independently requires fresh full exact-candidate validation.
Historical controller and fixture successes do not authorize a later artifact.

## Evidence-bound PR admission (#1747, #1748)

An agent earns PR admission only through complete live proof for the actual
candidate, accepted target and required policy. `PublicationReadiness` carries
that existing proof through the publisher; a saved historical success cannot
authorize a different present artifact. A target advance or changed source,
governance, execution tools or task custody requires fresh applicable proof.
PR admission is an observation for exact head/base identities, not authorization
to merge later. Failed post-creation admission preserves a separate rejection
and verifies that the matching PR is quarantined as a draft or already closed.

## Do What Must Be Done (#1690–#1692)

Maximize useful autonomous engineering per human intervention. Agents must
investigate discoverable information, make defensible engineering decisions and
verify uncertainty before delegating cognitive work to the human. The existing
orientation/mentor reflection protocol now accepts typed escalation proposals,
observes source predicates and policy/approval state, and challenges inadequate
proposals within its lifetime three-round budget. Human intent, explicit
authorization and exceptional decisions retain authority. The kernel neither
reasons as an LLM nor directly questions the human. Semantic exhaustion and
completed engineering work remain unproven by deterministic reflection receipts.

## Required test dependency coverage (#1672, PR #1684)

Test-only repairs must select the existing core or CLI lane that executes them.
`assets/tools/source_ci_profile.rs` includes the runtime and CLI recipe inputs,
shared consumer fixtures and Bazel declarations in that selection. An absent
selection is not successful test execution. This delivery retains the accepted
finite check IDs and complete recipes. Independently bounded shards, compilation
reuse and the five-minute timing requirement remain open under #1672; this
coverage prerequisite does not claim them. Exact-candidate validation remains
required after integrating accepted v0.145.3 source.

## Concurrent custody and diagnostic scope (#1469, #1661)

Independent tasks can author concurrently in distinct admitted worktrees. A task
lease has one live checkout binding; transfer, retirement and renewal preserve
fencing. Explicit shared-resource reservations govern integration and release
operations rather than excluding unrelated source work. Non-Git projects can
run bounded prerequisite diagnostics without being admitted for authoring or
claiming publication readiness. This repair retains the accepted master policy
and Decapod 0.143.1 release contract; it does not complete the broader ten-worker
or autonomous-runtime acceptance mandate.

## Evidence-grounded reflection before consequential action

Decapod helps agents reconsider a proposed action through optional bounded
reflection in orientation and mentor. It challenges a conflict with the current
plan or a literal ADR match, then recognizes an inspectable scope correction or
separately resolved governing gap. The ordinary orientation path remains simple.
Reflection is a reasoning aid: it establishes neither human authorization nor
semantic correctness, executed proof or completion. The kernel remains local,
daemonless and deterministic, with no model or new memory service.
See `core/mentor/reflection.rs` and `docs/architecture/bounded-reflection.md`.

## Published SDK adoption (#1638)

The client pins the normally published registry `dactyl-db =0.16.1` release
without changing local/cloud composition, session custody, role authority or
transport selection. Its patched `quinn-proto >=0.11.19` requirement must hold
for every resolved lock entry, including inactive dependencies. This adoption
does not enable HTTP/3 or establish hosted service acceptance.

## Governed cloud client and private custody (#1628)

The human runs `decapod init` once per repository and then talks to the coding
agent normally. The agent owns every subsequent Decapod invocation, including
sharing a browser sign-in link, bounded continuation, private session reuse,
refresh and explicit safe recovery. The user completes provider/account actions
without operating the CLI again. Pending sign-in is an honest incomplete
connection, not a reason to lose the user's task or create a duplicate task.

The agent carries the engineering request through Decapod's intent, task,
workspace, execution-history, validation and publication interfaces. It owns
sequencing and supported recovery, and returns an inspectable proof reference
bound to the checked source. The user supplies the outcome and required human
decisions, without manually orchestrating the command lifecycle. Decapod's
governance and configured validation remain the authority for admissibility
and readiness; an agent's completion message is not evidence.

Decapod's local-first governance kernel remains the system interface for agent
work. Optional cloud selection changes the operational task backend without
moving authorization policy into the agent or turning credentials into Git
state. `repo.backend = local|cloud` is the only project-level composition
choice. Dactyl owns discovery, physical connector selection, authentication
transport, account-completion transport, and cloud data I/O; Decapod owns
machine-private session custody and the bounded human-facing continuation.

The client must reuse valid sessions, serialize refresh, preserve interrupted
one-time outcomes, and expose pending/denied/action-required outcomes honestly.
Only service-confirmed completion plus an authenticated repository read permits
the init-ready message. This establishes current read access, not future write
or privileged authority. Local mode requires no cloud account. The implemented
task slice does not add full remote governance parity, pricing policy, hosted
PostgreSQL acceptance, or a release exception for an unpublished dependency.
Source: `core/cloud_client.rs`, `core/cloud_session.rs`, `core/todo.rs`, and
`lib.rs`. Fixture evidence and protected real-service evidence stay distinct.

## Current bounded-reader repair (#1571)

Restore ordinary local validation liveness on macOS by enumerating pinned
filesystem handles directly. The change must preserve digest equivalence,
streaming bounds, no-follow identity checks, and genuine failure results. It adds
no authorization exception, publication waiver, new datastore or cloud behavior.

## Rust consumer source-spelling coverage

## Product Outcome

Decapod keeps AI coding work tied to the human request, the repository's rules,
and evidence of what was actually checked. Its product outcome is work that
people can inspect, agents can continue, and the project can accept through
explicit governance gates.

Nix packaging proof must exercise the built Decapod binary independently of
checkout-local governance state. Shared CI checkout permissions must not require
loosening runtime storage security to smoke-check a package.

The harness chooses what to attempt and the agent performs the work. Decapod
resolves canonical state, decides whether the attempt is admissible, and judges
whether the resulting claim is proven. It does not choose the next action. A
passing verifier is not, by itself, an independently constrained verifier.
Each isolation axis needs its own usable evidence reference. A native-trace
label, a self-report, or a harness name does not prove that axis, and evidence
for one axis does not prove another. The verifier must also have reviewed the
same input digest as the completion evidence. `not_proven` stays distinct from
`failed`, and `unknown` stays distinct from `proven`. A capability is `stale`
only when a usable evidence reference is bound to a different governing
identity. An unknown judgment is not automatically a state blocker.

Concurrent local agents and worktrees must retain their own caller identity in
results, task ownership and audit evidence while sharing canonical storage.
The foreground broker's optional reusable connection must make bounded progress,
end with its owning foreground invocation, and hold transaction locks only for
actual database work. Migration and restore retain exclusive file-lifecycle
protection. An uncertain acknowledgement must never silently repeat a mutation.
Long repository paths must route through a real confined endpoint on Linux and
macOS; unavailable transport is an explicit error. Required broker acceptance
checks returned and persisted ownership, physical opens, lifecycle failures and
normal CI execution. This work does not merge, release, or close #1476.

The current follow-up repairs a demonstrated public Buildkite artifact-origin
compatibility defect in the released v0.121.0 controller. Accept the documented
exact HTTPS artifact host alongside the legacy bucket, preserving producer,
path, checksum, output and deadline checks. This independently qualified
controller prerequisite retains accepted master's existing source-bound CI API
attestation policy and every required source/native check. The original stricter
derived-release branch and its failed collection remain preserved until an
independently supported release can resume them; this fix does not close the
broader #1070/#1398/#779 or four-platform packaging requirements.

The maintainer delegated the functional safe-abstention decision after seeing two
meaningful ready controls approved and the third validly abstaining. Functional
delivery requires genuine approval on each tested backend and every adverse or
protocol control; a ready control may safely abstain, with its frozen expected-
accept mismatch preserved explicitly. This is no claim of perfect oracle agreement
or domain accuracy. Abstention still blocks readiness for that work. No production
threshold, model, prompt, numerical tolerance or deterministic gate changes.

The record must preserve what was asked, how the agent understood it, what
scope was accepted, what changed, and what remains unproven. That record stays
with the project when a conversation, process, model, or agent harness changes.
It connects human intent to agent work, tool execution, produced artifacts, and
the evidence and decisions needed for delivery.

## Human and agent experience

The human installs and initializes Decapod in the project (Homebrew primary, with Cargo and Nix as secondary alternatives):

```bash
brew install decapodlabs/tap/decapod && decapod init
```

They then give work to their coding agent, review its understanding and results,
and decide questions that require human judgment. The agent owns operational
use of Decapod: orientation, Constitution retrieval, task coordination,
workspace setup, specification authoring, evidence collection, validation,
and supported recovery.

The agent also takes on the development work needed to deliver the request:
understanding the project, planning, configuring build and test tools and CI,
implementing changes, repairing failures, and preparing work for review within
the agreed scope and authority. Decapod steers that lifecycle through project
rules, durable state, checks, and actionable feedback. Validation is one phase
of the work.

The human should not need to operate the governance CLI for each coding task.
Unclear intent, conflicting requirements, missing permission, and unavailable
proof must become clear questions or blockers rather than hidden assumptions.

When an agent changes machines, Git history alone does not establish local task
ownership. Explicit task-scoped transfer preserves the original identity, intent,
revision and relevant source history after the source yields and seals custody.
The receiver accepts a private artifact through a trusted operator handoff and
must regenerate machine-specific evidence. This bounded local mechanism covers
standalone tasks; connected/shared work and global exclusivity across disconnected
stores require further authority rather than an invented replacement claim.

## User and Actor Contract

- The human supplies intent, constraints, authorization, and judgment
- The agent interprets the request and repository, plans and performs the
  work, maintains specifications, and records evidence through Decapod
- Decapod maintains governance and coordination state, resolves supported
  project authority, checks invariants, and gates supported transitions
- The repository preserves source, specifications, accepted history, and
  durable records needed for later review and continuation

An agent-authored specification exposes the agent's understanding. Its presence
does not establish that the interpretation is correct. Likewise, a passing
check supports the behavior that check covers; it does not prove all possible
properties of the product.

## Scope

### Intent and context before implementation

Agents consult Decapod before committing to a design when intent, boundaries,
interfaces, or proof requirements are uncertain. The embedded Constitution,
project overrides, orientation, and scoped context help the agent identify
the next useful question or action. Resolved authority and context sources
remain inspectable.

Agents can draft work while a governing instruction is still unresolved.
Approval, execution, validation, and publication require a clear recorded plan.
When a recorded source resolves a question or contradiction, the revised plan
requires reapproval and affected proof must be run again. Pending spec decisions
require the explicit review-resolution transition.

An accepted change to selected-work policy requires a new approval before work
can continue. The same plan may be approved again after the repaired policy is
accepted. A decision that genuinely requires human authority still follows the
existing decision process.

### Bounded, coordinated work

Tasks, claims, sessions, and isolated workspaces establish who owns the work
and where it may run. Concurrent agents must not silently acquire one another's
assignments or overwrite the main checkout. Existing issue trackers may remain
the organizational record; Decapod coordinates accepted repository execution.
When agents publish a GitHub PR, the change title and description come from
explicit input or the branch's authored commits. Ambiguous commit history
requires an explicit title so reviewers can identify the intended change.

Completed work must remain tied to the task that was actually verified.
Changes to task intent or custody cannot inherit a prior passing result; the
kernel exposes stale evidence and requires supported revalidation before that
work can again authorize completion or dependent execution.

### Durable understanding and continuity

Living specifications describe the product. Plans and trajectories describe
the current work. Claims state conditions that evidence can support or falsify.
Knowledge and context records preserve useful project information across
sessions. These records must retain unresolved assumptions and obligations so
the next agent can continue without inventing a clean history.

Checkpoint creation must preserve that history at the mutation boundary. A reused
identifier cannot replace earlier evidence with revised work. Identical retries
remain safe; changed work gets a new checkpoint and independent validation.

Interrupted execution must distinguish recoverable state from current permission
to continue. A journal can restore the exact bytes and custody that it recorded;
it cannot turn missing history into observed history, or refresh old proof merely
by replaying it. Checkpoints of pre-journal state are explicitly migration
baselines. Resume compares current source, intent, plan, and applicable authority
with the recorded binding and fails closed on drift. This continuity is an
on-demand kernel operation, not a scheduler or background retry service.

### Evidence and accepted work

Agents define proof expectations, run the required checks, preserve results,
and repair recoverable failures. Decapod binds supported evidence to the task,
repository state, policy, and validation epoch. Governed publication remains
blocked while required checks, evidence, or approvals are unsatisfied.

Completion after integration is a separate decision from publishing new work.
An agent may finish its original task using durable full validation evidence
for the exact candidate commit, provided the task's intent and custody remain
continuous and that candidate's integration is independently established.
Advancing the accepted branch does not erase that historical execution.
Historical completion must not require a new pending PR or another agent's
workspace, and it must never authorize publication of a different candidate.
Missing historical proof remains missing; a green hosting-provider badge or
the legacy tracked prerequisite receipt cannot reconstruct it.

Obligation completion must remain true when inspected from a fresh session:
current transitive dependencies, proof outcomes, proof freshness, and a nonempty
state-commit root determine readiness. Cached status is advisory. Verification
must expose missing or corrupt evidence as a failed outcome. Publication checks
explicit completion attempts and their dependencies without requiring unrelated
unattempted backlog to be complete (`core::obligation`, `core::validate`).

### Local operation with explicit integrations

Release automation may create an ordinary branch at the accepted target before
authoring a change. That event must retain its verified identity without becoming
a candidate, a release exemption, or publication proof. Source changes on that
branch still require the normal immutable-range checks.

## Acceptance Criteria

The implementation and its tests must establish that:

1. Project intent, local authority, and the agent's interpretation are available
   for review before publication
2. Required session, claim, workspace, and boundary checks reject invalid
   transitions with actionable diagnostics
3. Durable state and required lifecycle evidence commit together; stale
   updates and ownership conflicts remain visible
4. A later invocation can recover current work, its evidence, and unresolved
   obligations from supported repository records
5. Required proof cannot be replaced by a completion claim, generated
   fingerprint, provider probability, or unrelated successful check
6. Validation distinguishes failure, missing evidence, partial proof, and
   readiness for the exact candidate and accepted target
7. Recovery preserves user work and historical evidence, stays bounded, and
   escalates conditions that the supported interface cannot resolve

For container execution, recovery includes retaining failed or interrupted
workspaces and successful local-only work whose commits were not returned.
Failed commands cannot trigger publication. Successful PR requests use the
same governed publication proof as other workspaces, and host foldback cannot
replace divergent commits. Automatic cleanup protects dirty work, tracked work
hidden by index flags, and added or changed refs omitted by branch foldback.
Ignored successful build outputs remain intentionally disposable. A reported
retention reason is recovery information, not evidence that the command passed.

The concrete proof surfaces are defined in [VALIDATION.md](VALIDATION.md).
These expectations specify behavior; this document is not a test receipt.

## Constraints

Decapod does not supply a model's intelligence, write the implementation on
the agent's behalf, or replace the coding harness and human review. It governs
operations routed through its supported interfaces; it cannot prevent an
agent from issuing unrelated shell, Git, or service commands outside them.

Deterministic records and checks do not certify arbitrary natural-language
meaning. Local session custody does not authenticate an external model
provider. Local fixtures do not establish hosted tenancy, deployment, or
live-container behavior. No fixed full-validation latency or service-availability
SLO is asserted here.

Requests that change consequential scope or contradict the accepted contract
require a decision. A recoverable check failure requires more work. Neither
condition is completion.

### External engine tooling

Decapod's proof boundary does not operate Dagger engines. Agent skills and
project CI may own that tooling outside the kernel, while native receipt
custody, receipt-independent prerequisites and required Buildkite execution
remain governed by their existing contracts. Retired Dagger configuration must
fail explicitly rather than silently discarding a required check.

## Continuous Intent Traceability

<!-- decapod:requirement REQ-INTENT-TRACEABILITY -->
The agent must preserve the human-originated change intent while proposing
updates to living specifications and implementation. Explicit requirement
identities may be attached to authored specs across changes. The read-only
reconciliation report exposes missing or orphaned references, unresolved
questions, and outdated source/spec snapshots without declaring semantic
alignment or granting publication authority.

## Immutable Change Impact

<!-- decapod:requirement REQ-INTENT-CHANGE-IMPACT -->
The agent must be able to inspect what implementation and authored living-spec
material changed between an exact accepted Git base commit and the current HEAD
commit, without permitting source observations to rewrite human intent. An
unmapped code change remains explicitly unmapped, incomplete or unsupported
inputs remain unproven, and the harness owns any proposed code/spec repair.
The kernel retains independent review, validation and publication authority.

## Bounded native storage inventory (#1630)

Measure Decapod, Dactyl and Propodus dogfooding stores before selecting a compact
representation. Native CLI/RPC inspection exposes exact counts, explicit bounded
samples and redacted size/reuse observations. Retain all stored history and the
accepted managed-cloud behavior. This PR supplies the measurement prerequisite;
field contracts, representation, migration, retention and full domain parity
remain coordinated work requiring measured budgets and further proof.

## Laya readiness scope

The sole model evaluator is optional Laya assessment after deterministic proof.
The kernel remains daemonless and local-first; model installation and inference
are not required for ordinary disabled-mode operation. No retired scientific
corpus, calibration threshold or old runtime implementation is current policy.

## Optional team publication gate

Teams opt into `[laya] mode = "required"` with the reviewed model manifest and
private runtime registration. Current deterministic proof remains mandatory;
only an affirmative Laya decision may permit an already-authorized PR step.
Rejection, abstention and missing/stale evidence retain repair/revalidation
instructions. Assessment never grants merge or release authority.

## Supplemental Rust worker verification

### Diagnostic collection and unresolved acceptance (#1445)

Native diagnostics must be executable before independent parity and readiness evaluation are available. Missing reference/holdout inputs are publication acceptance gaps, not dependencies of a device tensor probe or model forward pass. The agent must produce public, reproducible Rust verification inputs and auditable agent-curated repository cases; these labels are not human-reviewed ground truth. Source/native diagnostic success alone must not trigger feature publication or a completion claim.

## Validation Rules System

Decapod enforces governance through a unified, rule-driven validation system that
extends the Constitution and OVERRIDE.md authority model. Rules translate
applicable principles into mechanically checkable requirements.

The intent is to make governance mechanically enforceable while preserving the
existing authority hierarchy. Rules translate constitutional principles into
mechanically checkable requirements with structured remediation contracts.

Key intent:
- **Mechanical enforcement**: Governance violations are detected and reported
  automatically, not reliant on human review of natural language.
- **Structured remediation**: Every blocking rule provides actionable repair
  instructions distinguishing autonomous repair, human authorization, and
  evidence production.
- **Anti-bypass**: Kernel invariants cannot be waived by candidate-controlled
  policy changes. Override eligibility (NonOverridable, TightenOnly) is enforced.
- **Context awareness**: Rules declare applicability conditions; custody rules
  only apply in governed agent workspaces with active task claims.
- **Structured remediation**: Every blocking result provides actionable repair
  instructions with stable error codes.
- **Three-verdict system**: PASS/FAIL/UNVERIFIABLE with UNVERIFIABLE never
  treated as PASS.

The system extends the existing Constitution/OVERRIDE.md authority model:
Constitution (built-in defaults) → OVERRIDE.md (project overrides) → Task
constraints (governed plan) → Resolved effective rule set → Validation.

Seven built-in rules cover the existing governance responsibilities:
scope enforcement, protected paths, task ownership, workspace isolation,
evidence freshness, proof-backed completion, and file-touch budgets.

Overrides are declared in OVERRIDE.md under a dedicated VALIDATION_RULES section
with TOML-formatted fenced blocks. Override eligibility (NonOverridable,
TightenOnly, ConfigurableOnly, FullyOverridable) is enforced per-rule.

The validation rules gate runs as part of `decapod validate` after override
authority resolution and before project specs validation. Results include
policy fingerprint and validation epoch binding.

The system is accessible via `decapod validate`, RPC (`validation.rules.list`,
`validation.rules.evaluate`, `validation.rules.get`), and OVERRIDE.md.

## Validation Rules System Implementation Status

The validation rules system has been implemented with the following components:

- **Rule Registry**: Manages built-in rules, project overrides, and task constraints with proper precedence
- **Seven Built-in Rules**: Covering scope enforcement, protected paths, task ownership, workspace isolation, evidence freshness, proof-backed completion, and file-touch budgets
- **Actual Evaluators**: Connected to existing Decapod evaluators (scope validator, gatekeeper, workspace, evidence validator, workunit validator)
- **Three-Verdict System**: PASS/FAIL/UNVERIFIABLE with UNVERIFIABLE never treated as PASS
- **Structured Remediation**: Every blocking rule provides actionable repair instructions with stable error codes
- **Override Integration**: OVERRIDE.md support with TOML-formatted fenced blocks and override eligibility enforcement
- **Context Awareness**: Rules declare applicability conditions; custody rules only apply in governed agent workspaces

### Implementation Quality

- All validation rules unit tests pass (8/8)
- Clippy clean with `-D warnings`
- Cargo fmt clean
- Actual evaluators connected (no placeholder Pass returns)
- Override eligibility enforced (NonOverridable, TightenOnly, ConfigurableOnly, FullyOverridable)
- Anti-bypass protections: kernel invariants non-waivable, candidate-controlled policy changes rejected

The validation rules gate runs as part of `decapod validate` after override authority resolution and before project specs validation. Results include policy fingerprint and validation epoch binding.

## Immutable CI context and release projection continuity

Readiness must use the candidate's committed target configuration and immutable
provider change range. A genuine version-only release may refresh exact generated
projections without inventing an authored requirement change; every other source
change retains the authored-spec obligation. Product implementation and new regression coverage remain Rust-native;
the accepted CI carrier is unchanged. Repeated header refresh must preserve project-authored
Dockerfile bytes and must not introduce whitespace that makes the independent
projection check disagree with the actual validator. This focused #1397 delivery
contributes to #1052/#1069/#1070; it does not by itself prove their full lifecycle,
platform, hosted-custody or derived-release acceptance scope.

## Independent task execution and kernel bootstrap

Independent tasks must acquire custody before their worktrees exist, including
basic-trust agents modifying overlapping logical source files. Task identity is
not title similarity, a category, or a source directory. `core/todo.rs` keeps
claims independent while `core/authoring.rs` admits the actual actor's observed
checkout against a current lease. A named mutable resource still requires its
own exclusive custody. Source overlap requires integration reconciliation and
combined validation; it never proves completion by itself.

A correctable prompt-evaluator invocation error must not become a policy denial
or an allowance. The complete original prompt still needs successful evaluation.
Recovery and publication retain trust, exact approval, fencing and independent
proof requirements. Unsupported cloud profiles remain explicit and cannot fall
back to local authority. See `docs/architecture/concurrency-custody.md` for the
implemented boundaries and remaining hosted/native integration limits.

## Governed recovery without retrospective proof

Agents must be able to continue legitimate work when earlier immutable commits
lack their own checkpoints. The supported outcome is a new, properly admitted
workstream with a present-time gap observation and fresh proof, while the
original source history remains unproven. This change adds no trust elevation,
human-approval assertion, database maintenance privilege or publication waiver.

## Datastore efficiency mission

Preserve the minimum durable operational authority and evidence required for
local-first governed work. The first storage increment removes a structurally
redundant event index while preserving exact historical records and uniqueness.
Its benchmark reports disk allocation, fixture-only reclamation, WAL and latency
separately. It does not establish full cloud parity, hosted capacity, new retention
permissions or the overall 30% storage goal. Subsequent changes require independent
measurements and compatibility proof, as sequenced in `docs/datastore-v2/architecture.md`.

## Laya-only source cleanup

Remove retired model implementation, compatibility fields, fixtures and stale
documentation from the current tree. Preserve canonical proof/event bytes and
historical Git commits. Resolve obsolete carried obligations through the
supported governance CLI; historical resolution identifiers remain auditable
until their accepted merge allows normal workstream compaction.

## Relational index compaction intent (v0.136.4)

Preserve all Decapod domain rows, stable IDs, proof bindings, journal history,
and local isolation while eliminating nonunique indexes duplicated by existing
UNIQUE btrees' leftmost-key coverage. Do not delete rows, rewrite events, alter
WAL settings, run VACUUM, weaken integrity, or silently fall back from cloud.
This is a bounded local SQLite optimization. Full semantic parity with
Propodus Supabase remains a separately gated migration (Propodus #71).

## Refined terminal onboarding and managed cloud setup

Human setup follows Project, Preferences and Review, with recommended defaults,
focused customization and an explicit apply/edit/cancel decision. Interactive
setup creates no project, Git, governance or cloud sign-in state before approval.
People using an inherited terminal should still be able to cancel with Escape
when a process cannot open its controlling-terminal device.
Existing settings and full proof definitions survive refresh, with private
backups before changed config replacement. Local operation needs no account.

Cloud setup uses the accepted Dactyl-managed session flow after apply. The service
owns pricing, account requirements, assignments and repository access; the TUI
does not infer authority from a local roster. A pending or denied handoff is not
setup success. Managed-project selection and the protected paid customer journey
remain separate work and are not claimed by this presentation change.

## Explicit managed project routing

Managed cloud commands must distinguish the local Git checkout from a service-issued project reference. `cloud projects` lists authenticated project names; `cloud project use` selects an exact name or a previously shown entry; `cloud project create` explicitly materializes a project through the existing idempotent account contract. Selection does not grant access. Existing session custody and local operation remain independent of this account-routing cache.

The resolved native project also supplies the repository field of newly created tasks. Before the first possible write dispatch, the existing machine-private todo operation journal atomically binds the operation to a digest of its resolved service/project route. Preflight login and initial project selection retain the same operation ID; subsequent selection changes cannot replay an uncertain or successful write into another project. Older unknown records remain bound to their original canonical repository semantics. The real PostgreSQL consumer exposed the former Git-label write mismatch; that failed candidate supplies no successful native proof.

## PR 1666: accepted v0.143.2 source integration

Reduce anonymous GitHub discovery consumption while preserving exact-source proof, immediate denial behavior and the original invocation deadline. Quota hints govern waiting, not acceptance; this proposal does not establish current provider execution.

## PR1666 current-master integration

Incorporate accepted master 9b900254, including custody, protected-path/workunit fixes and the 0.144.0 source release. Preserve the quota-pacing feature and its original PR history, then repair hosted CI failures one at a time. No local test execution or independent full readiness is claimed.

## PR1663 integrated storage behavior

Integrate PR1663 on accepted master5e23ad68 and0.144.1 while preserving storage admission, lossless history and format obligations. Keep accepted custody, quota and runtime-owner changes. Historical benchmark claims remain historical; only fresh hosted execution can establish this candidate's checks.

## PR 1662: accepted v0.143.2 source integration

Expose only project-opted local database maintenance capabilities to the agent. Repository policy and exact operation authority govern diagnostics and safe maintenance; a project flag does not confer recovery, raw SQL, cloud privilege or task/checkout ownership.

## PR1662 current-master preparation

Preserve prepared PR1662 capability-scoped database maintenance before integrating accepted master3afa9df9 and the0.144.2 source release. Default-deny accepted policy, owner-only repair, bounded safe operations and non-destructive lock custody remain obligations. Hosted CI must establish the exact integrated candidate; no local tests are run.

## Independent collector closure (#1573)

Merged1666 supplies bounded anonymous GitHub quota pacing. Preserve required
provider/source/repository identities, explicit access denial and the invocation
deadline while reconciling actual complete collection evidence. Official0.144.3
completed the complete1658 provider contract without identity substitution. This
follow-up records the actual observation and separately validates its own task
and current candidate; a prior task's proof never completes this task by itself.
No new credential path, provider fallback, receipt authority or local tests.

## Required maintenance evidence completion (#1568)

The local-only capability engine merged in1662. Its standalone
`tests/sqlite_maintenance.rs` target was not explicitly part of the existing
required source recipe. Register those actual storage/CLI/RPC controls in the
required CLI contract target without substituting an adapter mock or changing
provider authority. Native SQLite absence must fail these required cases.
Cloud policy/delegation remains separately enforced by Propodus; local opt-in
and forged principal environment never establish authenticated cloud authority.
Hosted execution and exact-candidate readiness remain pending.

## Published SDK convergence (#1667)

Adopt the current published `dactyl-db =0.16.1` registry artifact, preserving
SQLite/Neon/default Supabase features and application-owned governance decisions.
The official sparse index reports non-yanked checksum
`1b41dde2e8be3fc986f7f5a7eb4e5bfb9af49d4c39dabe98fd74a0ccb4ad7ac6`;
the downloaded crate matches it. The 0.16.1 patch has identical `src/*.rs` bytes
to 0.16.0 and repairs upstream test compatibility. Version 0.15 adds bounded
resource accounting and scans; 0.16 adds logical connectors/session transport.
These additions do not confer application authority or independently prove a
hosted deployment. Exact candidate compatibility remains a hosted verification
obligation, with no local test execution.

## Diagnostic overrides cannot authorize readiness (#1659)

Git, tooling and fingerprint gate-skip variables support diagnostic fixtures;
their presence must never authorize full readiness, publication or verified
completion. The shared runtime must reject a full claim before prerequisites or
provider selection, and CLI/RPC/publication paths must preserve that boundary.
Existing CI-local and project-prerequisite diagnostics retain their explicit
partial scope and `publication_ready=false` behavior.

Use the existing judgment, validation-history and receipt owners. Keep historical
observations intact and require a fresh applicable validation after removing an
override. Real child-process regressions isolate environment changes and must
verify both rejected full claims and truthful diagnostics. No local test result,
current hosted success or completed repair is claimed by this plan.

## Observed workunit proof convergence (#1660)

The existing `record_proof_result` pass row is a declaration: it initializes both
proof epochs to None, and `ensure_verified_ready` currently checks only pass rows.
Durable execution binding and referenced-byte hashes preserve custody/integrity
but do not authenticate who observed a successful check. Whole publication has
additional gates, so misleading VERIFIED state is not by itself a proven forge
merge bypass. Preserve that distinction in real binary adversarial controls.

Converge VERIFIED with the existing canonical `validation_history` producer.
A current canonical observation must bind this exact task, workunit contract,
source, accepted target, policy and tool closure. Add only bounded references and
read-only applicability inputs to existing proof records, not a second datastore
or evaluator. Runtime terminal judgment must consume actual completed checks;
opaque additional gates remain unproven. Legacy declarations retain history and
require fresh observed proof, with explicit safe downgrade/recovery. No new
cryptographic trust root or OS-isolation claim is inferred from shared UID access.
No local tests run; supported real CLI/runtime and hosted proof remain required.

## Mixed-store recovery (#1657)

Provide explicit, versioned and idempotent recovery for a nonempty legacy TODO
store beside valid canonical task-journal state. Reuse datastore lifecycle,
maintenance authority and journal verification. Preserve original files, task
identities, chronology, custody/proof bindings and unknown outcomes. Diagnose
equivalence, divergence and corruption independently; do not implicitly merge
contradictory state, delete legacy input, reconstruct missing proof, or replay an
unknown mutation. Ordinary operation resumes only after an inspectable safe
recovery result. The empty-stub path is a bounded first repair; general nonempty reconciliation
remains unimplemented. Hosted regressions must exercise real store and recovery boundaries.

## Storage convergence follow-through (#1630)

Audit the current merged compact journal/event/component and bounded inspection
implementation before adding representation changes. Preserve canonical logical
hashes, custody, snapshot-consistent continuation, historical oversized values
and explicit physical-maintenance authority. Use supported native read-only
inspection for the Decapod, Dactyl and Propodus dogfood stores. Publish aggregate
measurements with binary/schema/codec identity and sampled/complete coverage;
these observations are not before/after savings or hosted PostgreSQL proof.

Hosted tests must cover any repaired inspection or reconstruction boundary.
Existing historical fixture benchmarks retain their original release/environment
scope. Cross-backend, scale, migration and deployment requirements remain open
until supported executable evidence establishes them. No live store repair or
physical compaction, policy weakening, local CI or payload publication is part of
the measurement pass.

## Accepted local verification requirements (#1658)

Decapod must preserve the repository-local verification contract already accepted
on the target. A candidate may add required checks, but replacing a command,
arguments, measured toolchain, environment, timeout or coverage declaration must
not become authoritative merely because the candidate recomputes a review digest.
`repository_profile` owns this preservation check; `validation_runtime` must apply
it before selecting an execution provider. A previously accepted strict profile
continues to require its existing external assurance.

The dedicated change restores the preserved repair against v0.144.3 and adds
real-process consumer regressions for repinning, additive checks and stale source.
Initial adoption remains supported. Requirement replacement needs a separately
accepted target-policy transition; this work introduces no candidate-side override
or new authority store. Hosted tests and exact-candidate validation remain pending
until their actual observations are collected; no local test result is claimed.

## Versioned mixed TODO-store recovery (#1657)

Add a supported explicit review/reconciliation path that can run despite the
mixed-store migration guard. Preserve canonical journal, both source histories,
ownership, proof bindings and unknown operation outcomes. Retire legacy input
only when the kernel independently proves that its authority is already present
in canonical state. Never replay a guessed task mutation or manufacture missing
history. Corrupt, changed, unsupported or contradictory inputs remain blocked.

Use existing physical coordination, task-journal verification, bounded evidence
and authoritative project policy. Local cooperative role labels remain distinct
from authenticated cloud authority and OS isolation. Recovery must be versioned,
inspectable and safely resumable after interruption. This work does not grant
historical exceptions, cloud maintenance rights or verified task completion.
Hosted checks provide execution evidence; no local tests or Buildkite runs are
part of authoring, and full native publication readiness remains unproven.

## Nix publication after squash releases (#1626)

Preserve Decapod's governed engineering and independent publication boundaries
while repairing Nix packaging eligibility. Both existing Nix gates must recognize
protected-master squash/linear release commits by their own release subject and
ordinary two-parent release merges by the second parent's release subject.
Unknown/root/octopus shapes and non-release subjects must not publish. Keep the
native GitHub-hosted ownership, protected ref/event restrictions, credential-free
selector, locked packaging proof and separate Cachix publisher unchanged.

Use actual Git histories to test the workflow scripts through Rust policy tests.
Hosted-only verification is required; no local tests, Buildkite queries or
automatic merging. This change does not claim that a historical missing Nix cache
entry has been populated: actual native packaging and authenticated publication
remain separate observations after acceptance.

## Canonical local-target proof (#1069)

Extend the existing repository-local verifier so an explicitly accepted local contract can read the canonical repository's accepted Git branch without a forge. The normal CLI must execute its reviewed checks through the sealed host and preserve exact source, accepted base, integration, tools, policy, and task custody. Candidate-only target opt-in and strict-profile or cloud fallback must fail closed. Local shared-user authority and separate remote publication remain explicit limits; the complete ten-worker A–H demonstration is still unproven. Hosted regression execution, rather than local test runs, will establish this slice's evidence.

## Decapod Labs media and documentation stewardship (#1707)

The independent Decapod Labs website owns the canonical visual identity and
original website marketing-media renderer. The Decapod kernel repository carries
only reviewed, generated copies of the approved mascot (SVG/PNG), animated
README GIF, product MP4 and poster. It must not add a marketing rendering
workflow to the kernel's source-CI workflow inventory.

The kernel's mdBook documentation is a separate technical product surface,
published at `https://decapodlabs.github.io/decapod/`. Its landing page uses
the approved Decapod Labs wordmark, official kawaii mascot, coral/cream visual
palette and the existing product video, with a direct link to the company
homepage. The technical manuals remain technical and preserve precise
definitions of scope, authority, proof and unsupported guarantees.

The landing page must not claim an unconditional sandbox, semantic correctness
oracle or hosted-cloud acceptance. No docs theme change, image, video or
successful media build satisfies Decapod's native validation/readiness gates.

## Documentation identity across the technical manual (PR #1741)

The documentation shell must present the canonical Decapod Labs identity on
all mdBook pages, in addition to the existing introduction content. The
persistent sidebar brand area uses the website-owned `assets/logo-a.png`
wordmark (dark Decapod text with strong-orange Labs text) beside the official
crab mascot when the light theme is selected. Dark mdBook themes substitute
the website-owned `assets/logo-c.png` wordmark for contrast, retaining the
same mascot. The landing-page company link uses `logo-c.png` and remains
accessible by its Decapod Labs name. The docs favicon remains the reviewed
mascot icon.

The public asset paths belong to `DecapodLabs/decapodlabs.github.io` and are
referenced by the technical book without duplicating or regenerating brand
artwork inside the kernel. Both palette variants must remain visually legible
at narrow viewport widths. A missing remote image must not prevent access to
the manual, its links, search, or code examples. Branding changes do not modify
authority, readiness, proof guarantees, or the scope of documented commands.

Acceptance requires inspecting the generated sidebar and landing page in both
light and dark palettes, confirming the correct asset references and accessible
names, and independently checking the publicly served Pages result. Passing a
source build alone does not establish that the public deployment occurred.

## Rust-native public documentation shell redesign

The public documentation remains generated with the reviewed mdBook v0.4.40
Rust binary and the canonical Markdown in `docs/book/src/`. Replace the default
mdBook visual shell through its supported `docs/book/theme/index.hbs` template
and project CSS without introducing an Astro, Node, npm, or external application
build system. Preserve the existing chapter filenames, document links,
search implementation, theme selection, print output and keyboard navigation.

Create a distinct Decapod Labs interface with a full-height navigational
chapter rail, branded sticky top navigation, roomy editorial reading surface,
contextual quick-reference rail at wide viewports, and a contrasting company
footer. The official mascot appears in the sidebar and reading rail. The
approved `logo-a.png` serves light navigation, `logo-c.png` serves dark
navigation, and `logo-b.png` serves the dark footer. Warm cream, the light
coral `#F19C76`, vivid orange `#F05B37`, restrained plum, generous rounded
surfaces and tactile card treatment form the visual identity. Maintain proper
focus indicators, legible code and tables, narrow-screen sidebar behavior,
contrast and reduced-motion preferences. The original product film remains
on the landing page without introducing autoplay with audible sound.

The browser presentation is explanatory documentation for humans and external
readers; the installed Rust binary retains authority over agent-facing,
versioned operational instructions. Theme assets and layout never authorize
changes to scope, governance policy, completion or evidence. Success requires
an actual mdBook build, structural checks on the rendered navigation and links,
responsive review and independent observation of the published Pages site. A
source build alone does not establish publication.

The report's manifest and managed Docker pin must be generated by the actual
0.148.7 evaluating binary. An earlier CI-local pass with 0.148.6 projections was
not full readiness. Only supported CLI regeneration repairs that metadata;
the current candidate still requires complete fresh proof before publication.

## First-class BYOA and agent-invoked metacognition documentation (#1789)

Make the public mdBook and README landing experience accurately express how
engineers and coding agents use Decapod in practice: humans prompt their chosen
coding agents (Codex, Claude Code, Cursor, Antigravity, or custom harnesses);
coding agents invoke Decapod at decision, custody, workspace, and validation
boundaries; parallel work coordinates claims, leases, and worktrees while
preserving Git/review/CI conflict boundaries; the embedded Constitution acts as a
subordinate reference canon inside the governed loop; and both `backend = "local"`
and `backend = "cloud"` keep governance state repo-native.

Three concrete reader journeys (switching agents mid-repo, two engineers working
with different agents in parallel, and recovering from failed validation on an
exact revised commit) plus explicit negative cases (conflicting claims, expired
leases, unregistered/malformed RPC, stale proof, and Cloud denial) are grounded
in the `0.148.14` binary CLI/RPC help and existing integration tests.

## Independently observed autonomous engineering (#1757, #1758)
An external coding agent's statement of completion does not prove its actions.
The existing flight recorder gains a read-only, digest-bound acceptance export
over actual host, kernel, Git and forge observations. The objective is a real
unattended failure, kernel rejection, agent diagnosis/correction, fresh required
proof and exact-subject publication. Scripted coverage, kernel authority,
cooperative observation and independent GitHub policy remain distinct. Safe
exports can drive website-owned launch media; the kernel never renders video,
authenticates arbitrary capture labels or imports publication authority.

## Real-agent acceptance and release-bound projections
The issue1758 Pi experiment is actual inference, not a deterministic repair imitation. The read-only observer must preserve its real required-check failure, new model-requested repair after returned feedback, fresh exact-subject native proof and independent GitHub readback. Subsequent source/base controls retain historical admission while clearing current applicability. Operator probes, PR creation, observed admission and merge authorization remain distinct. Source implementation readiness is separately required; a successful fixture export cannot excuse a stale managed container pin or failed source CI. Regenerate release-bound surfaces through native Decapod, checkpoint and rerun full configured validation after release movement.

## Current continuous-governance audit (#1069)

Refresh the existing implementation map against accepted Decapod0.145.6 master
without changing the kernel, validation policy or publication authority. Separate
accepted code from pending PRs, and source-bound executed observations from
unexecuted requirements. Cover exact proof, observed workunit acceptance,
diagnostic overrides, workspace/custody, local readiness and cloud independence.

Keep missing native runtime integration, complete ten-worker A-H proof,
independent exception/cloud authority, unsupported workspace-store convergence
and five-minute sharding explicit. A green source-CI record does not become a
full native publication receipt. Preserve the existing architecture and SQLite
foundation; do not implement a competing engine to satisfy an older ticket.
Documentation-only changes use hosted verification and no local tests or
Buildkite evidence collection. Previously merged fixes need accurate tracking,
not duplicate implementation or unsupported issue closure.

## Accepted v0.146.0 audit reconciliation

This map now uses accepted master `e9c40e929ee33aa5443c38b57276f96111db0b92` and the installed 0.146.0 kernel. The accepted #1699 bounded escalation CLI/RPC reference is implemented and covered by its exact-source execution; it is not complete external runtime adoption, semantic reasoning proof or the ten-worker A–H demonstration. Prior baseline paragraphs remain historical audit context. Pending #1697 physical recovery and #1702 canonical local-target admission are kept separate from accepted enforcement until individually verified and merged. Source-CI diagnostics do not substitute for the unchanged full native provider contract.

## Read-only workspace diagnosis (#1071)

Operators and agents need one command to identify the next recovery step
when a workspace is blocked. The diagnostic shows accepted authority and
worktree proposals separately and continues to explain malformed config
without bootstrapping or repairing state. Verification and admission stay
with the existing governed operations.

## Independent PR review diagnosis (#2054)

Agents can identify when an exact open pull request with passing required
checks needs an independent reviewer. The diagnostic keeps this constraint
tied to the observed candidate, accepted base and current GitHub review
decision. An active protected-branch update restriction can require separate
administrator action. Broader dependency views and cross-host evaluation
remain open.

## Workspace inventory cost (#2034)

Growth in the linked-worktree inventory should not cause unrelated validation
calls to repeat the same path resolution for every directory. The cleanup pass
reuses a worktree lookup and active task list for one scan. This addresses
inventory overhead. Forge merge reconciliation and the complete reclamation
lifecycle require separate evidence.

## Recorded instructions and independently accepted requirements

Keep the original request and ordered clarification history available across a cold handoff. A recorded revision identifies its observed or declared source. A provider account observation supports provenance without authenticating human approval. Pending decisions remain visible after reinitializing the same plan. Resolving a decision requires a fresh plan acceptance before the existing execution evidence can be used.

## Independently accepted GitHub Actions preflight (#1890)

A strict `decapod.pr-readiness.v1` source publication can use GitHub Actions (`[proof].validation_github_actions_preflights = true`) only when the accepted target independently selects that carrier and retains the reviewed dual-root executor. The carrier enforces the same complete finite source-CI and candidate-build graph (`readiness_profile::required_source_catalog_for_provider` with `evidence::Provider::GithubActions`) and source/target freshness checks, while CI-local `validate` remains diagnostic (`scope=ci_local`, `publication_ready=false`). Candidate configuration changes cannot opt a branch into a different strict source-CI carrier (`GITHUB_SOURCE_CI_POLICY_NOT_ACCEPTED`, `SOURCE_CI_PROVIDER_NOT_ACCEPTED`); live strict-carrier activation awaits separate maintainer target-policy acceptance.

## GitHub preflight timing (#1400)

Operators need to distinguish time waiting for GitHub Actions from time
collecting custody and checking terminal run identity. The validator records
those measurements for the exact candidate and accepted target. Comparable
queue, build, and end-to-end performance measurements remain separate work.

## Version-only release proof

Decapod release metadata must remain independently distinguishable from source, policy, dependency and authored-spec changes. Its existing immutable classifier and exact projection verifier own this boundary. A canonical Decapod source checkout may retain version-bound agent entrypoints under its already accepted source-development policy. Release proof must preserve those exact committed bytes when that policy verifies origin, immutable source ancestry, canonical template payload and each version-bound fingerprint. This does not permit a caller-selected header or a source/configuration change to masquerade as release metadata. Required Actions will exercise this correction; implementation and registered test locations alone are not passing evidence.

The current candidate integrates accepted release0.153.2 at34b98ab1. Its first Actions attempt was rejected before execution after the accepted target advanced; that refusal remains historical. Release projections are regenerated through official0.153.2, and the complete105-file source inventory is independently remeasured. The reviewed regression fixture is the only inventory input changed from the accepted base. GitHub Actions for the integrated exact candidate remain required; old passes and source registration do not establish current execution.

Actions exposed a standalone-tool integration error in the first current-base candidate: the shared verifier could not call its crate-private source reader. The existing read-only predicate is now exported as an internal documented-hidden helper for that wrapper. Source-lineage regression setup stays in the library-only harness; the standalone wrapper retains its existing complete shared regression suite. No test is removed from the required library execution.

The full Supabase-enabled library execution caught a test-fixture identity omission: the release-version helper must retain the canonical Cargo package repository field when it reuses the existing published-root source fixture. The correction changes fixture construction only; origin, ungrafted ancestry, committed template and immutable entrypoint checks remain strict. Prior failed candidate eee794ba and actual job136182283538 remain preserved.

Release projection integrity and retained observer-run completeness are separate proof surfaces. A successful version-only comparison cannot turn missing run boundaries or incomplete tool observation into an autonomous-admission claim; the existing acceptance observer retains that judgment. Preserving source-entrypoint versions grants no observation coverage.

## Portable encoding interpretation assurance

The existing governance interoperability work now includes a narrowly versioned raw-JSON decoding contract at `docs/conformance/json-v1.md`. Its purpose is to make the independent standard-library Python consumer agree with the real native RPC parser on malformed input and legitimate Unicode, finite-number and nesting boundaries. The 22 pinned inputs protect rejection and ordinary read-only operation. This is one encoding-plane correction; it does not complete the independent governance-envelope profile or authenticate imported proof, approval or custody.

The encoding profile and independently retained agent-run coverage remain separate. Matching decoder reasons proves only the declared raw-input interpretation scope; it cannot substitute for required run boundaries, tool observations or the actual agent closing event. Missing observer coverage remains unknown even after every encoding vector passes.

The independent JSON encoding vectors remain a bounded parser compatibility check alongside accepted recorded-instruction readiness in `src/decapod/plan_governance.rs`. Agreement on Unicode, finite numbers, duplicate keys and nesting cannot converge unresolved instructions, satisfy spec review, or confer current publication authority.

The accepted v0.154.0 package epoch (`0f44f780`) is integrated before encoding validation. The conformance harness obtains executable identity through the documented read-only `decapod system version` command; unsupported top-level version flags are not execution evidence. Native regeneration supplies the current release projections, while the independent decoder and all pinned raw inputs remain separate from authorization and full native admission.

## Houseboat Core Engine, Darkmatter Read-Only Contract, TS/Pi SDK, and Storage/Recovery Completeness (#852-#859, #1711, #1277, #1630, #657, #1024, #1367, #880, #1763)

Decapod's local-first governance kernel now exposes decoupled Houseboat primitives in `src/decapod/core/houseboat.rs` and `src/decapod/core/mooring.rs` so multi-agent fleets, workspace lifecycles, drift policies, collaboration boundaries, durable journals, motion adjudication, degraded resilience modes, and shared principal-level resource budgets can be evaluated deterministically without weakening custody or adding background daemons.

- **Fleet coordination & 3-worktree reconciliation (`#852`, `#1763`)**: `FleetCoordGraph` models typed edges (`depends-on`, `conflicts-with`, `supersedes`, `derives-from`, `integration-required`), rejects cyclic dependency/derivation graphs, blocks superseded or conflicting workunits, and gates multi-workunit merges (including 3-worktree combined-candidate negative controls in `tests/houseboat_engine.rs`) on an exact `CombinedReconciliationProof` bound to participating heads and accepted target SHA.
- **Workspace lifecycle, drift seaworthiness, mooring contracts, journals, motion & resilience (`#853`-`#858`)**: Explicit workspace lifecycle transitions preserve dirty worktrees and surface leaked containers/mounts/temp credentials; configurable `DriftPolicyConfig` avoids hardcoded blocking-only projection severity while detecting unsupported toolchains and deprecated APIs with bounded, uncertainty-preserving remediation proposals; `CollaborationContract` and `MooringRegistry` fail closed on expiry, revocation, boundary escape, or tampered artifact wrappers; `DurableJournal` and `reconcile_machine_journals` preserve incomplete transitions and refuse silent last-writer-wins; `MotionAdjudicator` flags premature/out-of-scope/stalled work and dual-path mismatches; dependency classification separates critical stops from typed degraded modes with explicit exit-degraded evidence contracts and resumable partial-write recovery.
- **Principal-level resource budgets & uncertain-effect holds (`#859`)**: `ResourceBudgetLedger` enforces atomic principal ceilings and per-child limits (`6+6 vs 10`, `3x4 vs 10`, `5+5` exact fit) and keeps `UncertainHold` allocations occupied past expiry until reconciled by an authoritative owner with a matching fence token.
- **Darkmatter read-only boundary (`#1711`) & TS/Pi SDK (`#1277`)**: `docs/architecture/darkmatter-readonly-contract.md` and `tests/fixtures/darkmatter_readonly_snapshot.v1.json` define the repository-bounded read-only snapshot contract (keeping UI assets strictly out of `DecapodLabs/decapod`); `bindings/typescript/` and `packages/pi-decapod/` provide a zero-dependency library-safe TypeScript client (`AbortSignal`, isolated env, zero `process.exit`) and Pi lifecycle extension that keep raw observed human prompts distinct from agent interpretation and classify direct host writes honestly as `outside_native_enforcement`.
- **Storage, knowledge attestation, init matrix & crash recovery (`#1630`, `#657`, `#1024`, `#1367`)**: Local SQLite compaction benchmarking (`run_local_storage_compaction_benchmark` + `docs/datastore-v2/compaction-benchmarks-v0.162.0.md`) explicitly separates measured local SQLite metrics from unavailable hosted PostgreSQL coverage; `KnowledgeAttestation` enforces write-time source attestation, secret rejection, and human+evidence promotion gates; `reconcile_after_crash` refuses stale repository HEADs, changed instruction revisions, and pending unknown outcomes. Live multi-host/hosted/external-repo arms remain explicitly open and tracked via `Refs`.

## CI Workflows, Dual-Root Readiness Profile, Manifest Relocation, and Governed Automation (#1079, #1122, #1047, #1134, #1388, #1626, #1672, #1879, #1890, #1573)

- **Specs manifest relocation (`#1079`)**: `.decapod/managed/.manifest.json` is now the canonical living-specs manifest path across `src/decapod/core/project_specs.rs` (`LOCAL_PROJECT_SPECS_MANIFEST`), scaffolding, `.gitignore`, `validate.rs`, `pre_build_validate.rs`, `release_projection_drift.rs`, `integration_removal.rs`, and CI scripts (`health.sh`, `standalone-validation.sh`), with backward-compatible read fallback to legacy `.decapod/managed/specs/.manifest.json` and automatic cleanup on refresh.
- **Content-bumping `specs.refresh` (`#1122`)**: `project_specs::refresh_specs_from_codebase` deterministically updates a bounded source-derived `codebase-contract` marker block in each living spec (modules, CLI/RPC surfaces, workflows, integration test targets, state/ops/security surfaces) while preserving 100% of authored semantic prose and keeping generated blocks excluded from `material_spec_body()` so `#1183` still requires authored prose.
- **Fast pre-build CI gate (`#1047`, `#1134`)**: `.github/workflows/ci.yml` executes `pre-build-validate` (`assets/tools/source_ci/pre-build-validate.sh`) immediately after `release-metadata` and before heavy build/test/lint jobs, failing fast when `.decapod/config.toml`, `.decapod/governance.json`, `.decapod/managed/.manifest.json`, living-spec hashes, or 64-hex `decapod-fingerprint` entrypoint SHAs are missing or stale; `src/decapod/core/pre_build_validate.rs` enforces the same structural and SHA-256 checks locally.
- **Parallel core/CLI CI sharding & release-cut ruleset alignment (`#1672`, `#1879`)**: `Tests (core)` and `Tests (cli)` split into three parallel shards each (`test-core` `1/3..3/3`, `test-cli` `1/3..3/3`) with fail-closed aggregator jobs retaining the exact `Tests (core)` and `Tests (cli)` check names; `test-core`, `test-core-status`, and `supabase-consumer` remain scheduled on version-only release cuts so ruleset `12701816` receives both required named checks.
- **Independent Cloud consumer fixture proof** (#2084) preserves the full feature-enabled Rust library suite as a prerequisite of the required Core result. The offline consumer result covers its exact recovery unit fixture and eight named integration targets on both ordinary work and version-only release cuts. An independently released executor and an exact reviewed carrier are prerequisites for the change in proof ownership.
- **Governed scheduled docs auto-sync (`#1388`) & Nix tag publication (`#1626`)**: `.github/workflows/docs_autosync.yml` replaces raw `create-pull-request` with `assets/tools/docs_autosync_governed.sh` (`begin-pr`, trajectory init/record, `specs.refresh`, exact-material `checkpoint`, `verify-checkpoints --publication-material`, non-force push, fail-closed drift report); `.github/workflows/nix-flake.yml` covers squash-merged commits and SemVer `v*` release tags under native-only publication ownership.
- **Non-Buildkite GitHub Actions preflight activation (`#1890`) & ETag conditional polling (`#1573`)**: `.decapod/config.toml` transitions from Buildkite (`validation_buildkite_preflights = false`, `[proof.ci_attested]` retired) to the independently reviewed GitHub Actions carrier (`validation_github_actions_preflights = true`); `PublicGithubReads` (`src/decapod/core/snapshot_provider/mod.rs`) and `github_quota.rs` support bounded in-process `If-None-Match` ETag revalidation so HTTP 304 polls preserve anonymous rate-limit quota without caching across runs.

## Crash Durability, Consistency Model Checking, Derived-Index Atomicity, and Security Boundary Enforcement (#1934, #1935, #1936, #1964)

- **Hardening & assurance closure (`#1934`–`#1936`, `#1964`)**: Closes real boundary gaps identified during post-cutover verification without altering authority boundaries: (1) enforces exact origin authority and canonical path allowlisting in `container_signer::extract_origin_relative_path` (`src/decapod/core/container_signer.rs`) so suffix/port/userinfo/fragment/path-traversal smuggling cannot mint host-signed DPoP proofs (`RULE-SIGNER-ORIGIN-010`), paired with `RULE-HTTP-AUTH-011` (`http_transport::verify_bearer_token` inside `handle_single_connection`); (2) makes `lcm::rebuild_index` and `lcm::rebuild_index_from_ledger` (`src/decapod/plugins/lcm.rs`) atomic under `BEGIN IMMEDIATE ... COMMIT` while preserving existing `originals_index` rows on content-hash validation failure; and (3) proves `workspace_lifecycle::reserve` staging-to-publish `SIGKILL` recovery + CLI `govern workunit recover`, a deterministic 48-step multi-agent + clock-anomaly lease model checker (`tests/lease_fencing_consistency_1935.rs`), and `federation` + `lcm` + `context_capsule` rebuild convergence (`tests/derived_replay_1936.rs`).

## Whole-Repo Egress Scanner & Cloud-to-Local Revocation Gate (#1944)

- **Whole-source egress inventory enforcement (`src/decapod/core/model_assets.rs`, `tests/trust_egress_gate.rs`, `docs/trust-and-egress-inventory.md`)**: Closes the gap between Decapod and Dactyl/Propodus static egress gates by (1) validating model asset download URLs through `trust_egress::validate_egress_url(url, &[])` prior to file creation or `/usr/bin/curl` execution; (2) scanning all production `.rs` files under `src/decapod/` (`#[cfg(test)]` stripped) so any newly added outbound `curl`/`gh`/socket/HTTP sink or production `https://` host fails CI unless registered in `REVIEWED_OUTBOUND_SOURCE_SINKS`, `DECLARED_EGRESS_CHANNELS`, and `docs/trust-and-egress-inventory.md`; and (3) exercising runtime `DECAPOD_CHECK_LATEST` and `backend = "cloud"` -> `cloud logout` + `backend = "local"` revocation across restarts under a live loopback trap (`Clack#10` stays outside scope and `#1944` remains open).

## Validation Custody, Sidecar History, Maintainer Signer Enrollment, and Docs Alignment (#2866, #2867, #2868, #2869, #2870, #2871, #2874, #2875, #2882)

- **Witness-store migration documentation parity (`#2866`)**: `src/decapod/core/docs_cli.rs` and regenerated `docs/agent/config-schema.md` replace stale `migration_checkpoint.json` / `migration_receipt.json` / `.decapod/data/state-migrate.lock` prose with the live post-consolidation contract: `$TMPDIR/decapod-locks/state-migrate-<repo-hash>.lock` and `<parent>/<repo>.decapod/.local/witnesses.db` (`host_kv_meta`, namespace `state_migration`), while documenting legacy JSON read-only fallback.
- **Zero-CLI pre-PR GitHub Issue maintainer approval & PKCS#8 v1 tolerance (`#2882`, `#2867`)**: Adds `--github-issue <ISSUE_NUMBER>` to `decapod govern policy contract-transition consume` (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/plugins/policy.rs`, `src/decapod/core/repository_profile.rs`) so a human repo owner/maintainer (`ADMIN`/`MAINTAIN`/`WRITE`) can authorize an intentional breaking Layer B contract transition prior to PR creation simply by commenting with explicit `approve`/`approved` intent and the exact 64-hex `transition_id` on the tracked GitHub issue — requiring zero `openssl`, zero `.pk8` keyfiles, and zero human terminal commands while enforcing live re-verification, bot/agent/unprivileged/revocation rejection, and fail-closed API errors. Also preserves legacy Channel A `maintainer-signer {init, status}` (`0600` external Ed25519 key enrollment preserving `webauthn_keys`, rejecting `DECAPOD_AGENT_ID`) and extends `contract-transition sign` to accept standard 48-byte RFC 5208 / RFC 8410 PKCS#8 v1 Ed25519 DER keys after verifying the derived public key matches the enrolled signer entry.
- **Sidecar validation history target & workunit lookups (`#2868`)**: `validation_history::lookup_for_target` and `validation_history::lookup_current_workunit` (`src/decapod/core/validation_history.rs`) read `refs/decapod/governance/verification` when `history_uses_sidecar()` is active, preserving deterministic total order, revocation/supersession disposition filtering, target-vs-full isolation, task custody rechecks, and fail-closed Cloud refusal.
- **Fail-fast `validate` startup disk-headroom preflight (`#2869`)**: `workspace_capacity::require_validate_disk_headroom` (`src/decapod/core/workspace_capacity.rs`, wired in `src/decapod/core/workspace.rs`) enforces the committed 32 GiB host reserve plus optional `[workspace].validate_headroom_bytes` during fast structural preflight before launching multi-minute native/dual-root/remote suites, surfacing `decapod workspace prune-merged` reclaim hints without lowering the 32 GiB reserve.
- **Verified mixed-attempt CI custody and accepted advisory CI job classification (`#2870`)**: `snapshot_provider/{github_artifacts,provider,read_authorization,automatic}.rs` and `validation_runtime/snapshot/source_import.rs` bind each required job's artifact custody to its own verified `job.run_attempt()` (`1..=run.run_attempt`) on the same immutable `(run_id, head_sha)` across `/rerun-failed-jobs`, and classify accepted-base `[proof].advisory_ci_jobs` non-blocking warnings strictly disjoint from required catalog obligations.
- **Go whole-package Pass 1 dual-root overlay scoping (`#2871`)**: `repository_profile::collect_candidate_only_go_test_paths` and `native_proof::snapshot::overlay_accepted_base_verifiers` exclude net-new candidate-only `*_test.go` files absent at `accepted_base_sha` from the Pass 1 snapshot while keeping every accepted-base test file overlaid and Pass 2 executing all candidate tests.
- **Non-interactive sidecar Git execution (`#2874`)**: `sidecar_state.rs` unconditionally forces `GIT_TERMINAL_PROMPT=0` and `GCM_INTERACTIVE=never` across `git_in_dir`, `partial_clone_blobless`, `fetch_targeted_refs`, `atomic_push_refs_cas`, and `push_writer_ref_with_retry` so unauthenticated remote sidecar fetches in CI/container runners fail fast under `INV-BOUNDED-VALIDATE` instead of deadlocking on `/dev/tty`.
- **Darkmatter/Cloud `todo` JSON backend label parity & unified Memoria Cloud routing documentation (`#2875`)**: Fixes `src/decapod/core/todo_state.rs` (`todo_backend_label`) so `decapod todo` JSON envelopes report `"backend": "darkmatter"` when backed by Memoria Cloud (`SidecarStateRepo::is_cloud_memoria() == true`, initialized via `decapod init --proof --backend cloud` or `[repo].backend = "darkmatter"`) instead of falsely hardcoding `"backend": "state"`, while documenting unified Memoria Cloud routing (`DECAPOD_CLOUD_TEST_ORIGIN` under `DECAPOD_TEST_MODE=1`, zero local Git sidecar or SQLite fallback) in `src/decapod/core/docs_cli.rs` and `docs/agent/config-schema.md`.

<!-- decapod:declared-capabilities:start -->

## Declared Capability Surfaces

These declarations select authoring and proof obligations; they do not attest implemented runtime guarantees.

- `agent-helper`
- `authentication`
- `authorization`
- `background-processing`
- `control-plane`
- `event-driven`
- `external-integrations`
- `governance-kernel`
- `persistent-state`
- `scheduled-jobs`

<!-- decapod:declared-capabilities:end -->

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- Tracked significant codebase files: 876 across `.config/` (1), `.github/` (14), `Cargo.lock/` (1), `Cargo.toml/` (1), `README.md/` (1), `assets/` (44), `bindings/` (9), `docs/` (4), `examples/` (1), `packages/` (4), `src/` (389), `tests/` (407)
- Core modules: 250 | Workflows: 12 | Integration targets: 277
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `1cd61b489310b76ba77ca0d5ee6340c19c605c751b95b83e5602cf6fe1d73cd6`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (14 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (44 files), `bindings/` (9 files), `docs/` (4 files), `examples/` (1 files), `packages/` (4 files), `src/` (389 files), `tests/` (407 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->

## Outcome-Implied Professional Responsibilities, Behavior-Relevant Proof & Authorized Delivery Endpoints (`#1981`, `#1982`, `#1983`, `#1367`)

Closes the end-to-end outcome-delivery gap when a principal issues a terse outcome request (such as `"roll the dice on the agy tui ux"` or a domain-specific improvement) without spelling out multi-step engineering, UX, verification, or Git delivery mechanics:

- **Domain-aware professional responsibility inference without prompt keyword gating (`#1981`, `src/decapod/core/professional_defaults.rs`, `src/decapod/lib.rs`)**: `compose_governing_request` preserves `original_request`, `task.title`, `task.description`, and accepted `clarifications` losslessly; `classify_task_profile` and `derive_professional_contract` infer cross-functional `DerivedProfessionalDuty` items (`ProductResearch`, `DesignUx`, `EngineeringQa`, `SecurityPrivacyDataOps`, `DocsSupport`, `CommercialOrg`) from domain context and affected paths without requiring literal `"fix"`, `"bug"`, or `"test"` keywords, keeping non-code business deliverables (`SourceBackedBusinessArtifact`) and spelling-only prose changes proportionate (`ProportionateProse`) while surfacing all `>5` duties across `infer orientation`, `govern plan status`, `rpc --op context.resolve`, and `govern workunit status`.
- **Outcome-relevant, non-vacuous, fresh evidence admission (`#1982`, `src/decapod/plan_governance.rs`, `src/decapod/core/professional_defaults.rs`)**: `refine_plan_duty` rejects dropping explicit human requests (`EXPLICIT_REQUEST_CANNOT_BE_DROPPED`), relabeling required duties as optional (`REQUIRED_TO_OPTIONAL_FORBIDDEN`), and unsupported N/A claims; `evaluate_duty_coverage` and `validate_plan_progress_at_root` reject `"green tests, broken UX"` (`REQUESTED_BEHAVIOR_UNCOVERED`), zero-collected/zero-assertion runs (`VACUOUS_OR_EMPTY_CHECK`), missing negative controls (`MISSING_NEGATIVE_CONTROL`), unobserved agent assertions (`UNOBSERVED_AGENT_SUMMARY_ONLY`), and stale candidate/target/policy bindings (`STALE_DUTY_EVIDENCE`) before promoting `PlanState::Done`.
- **Delivery policy (#1983, #2783)**. A green, validated PR can be merged by an agent when forge rules permit. A repository opts in to human PR review with `[governance].require_human_pr_review = true`. Explicit user limits remain binding. Preserve direct merge opt-in, duty coverage across restarts and readback of uncertain remote operations before retrying with the same operation and PR identifiers.

## Minimal Lawful Recovery Set for Compound Refusals (`#2011`)

When a governed operation fails due to multiple simultaneous unmet requirements (such as an expired task lease, a stale accepted-target read, and stale validation proof), Decapod returns a deterministic, bounded, ordered recovery plan under existing authority rather than a single misleading first fix, speculative `agent.init`, or repeated human reprompting.

- **Scope & non-goals**: Extends existing typed RPC errors (`src/decapod/core/rpc.rs`, `#1948`), effective grants (`src/decapod/core/effective_grant.rs`), obligation ledgers (`src/decapod/core/obligation_ledger.rs`), and workunit continuation without introducing a new planner, AI policy judge, persistent state store, or auto-approval path.
- **Guardrail**: A recovery recipe may narrow what the agent tries next; it never expands permissions, grants approval, bypasses a gate, or authorizes mutation (`grants_authority: false`, `authorizes_mutation: false`).
- **Rollout boundary**: Proof cases 1-5 (compound lease+target+proof closure, authority minimization + non-inferred human grants, uncertain post-send readback precedence over duplicate writes, 120-graph exhaustive oracle + mutation tests, and CLI zero-reprompt compound refusal shrinking) are implemented, verified in `tests/minimal_recovery_plan_2011.rs`, and released in `v0.170.0` (`#2011` closed).

## Bounded Executable Counterexample Verification Contract (#2010)

- **Falsifiable behavior admission (`src/decapod/core/counterexample.rs`, `src/decapod/core/validation_runtime.rs`, `tests/counterexample_admission_2010.rs`, `docs/counterexample-verification.md`)**: Adds the versioned (`1.0.0`) optional producer/consumer contract and `counterexample.evaluate` RPC for bounded executable counterexamples against explicitly accepted behavior requirements without introducing a new agent runtime, daemon, database, or cloud dependency. Distinguishes `confirmed_regression`, `preexisting`, `invalid_reproducer`, `inconclusive`, `environment_dependent`, and `unverified_hypothesis`, enforces Ed25519 runner signature + exact repository/worktree/tenant/task/plan/lease/candidate/base/requirement/policy binding + replay detection, emits bounded developer findings and offline SARIF `2.1.0` logs, keeps diagnostic output informational until required by accepted policy while preserving original proof plans, reports missing measured sandbox/VM/container containment honestly as `unsupported/not_run` (rejecting POSIX rlimits alone), and gates optional producer activation on the paired held-out benchmark (`decapod.counterexample-benchmark.v1`, released in `v0.170.0`, `#2010` closed).

## Released `v0.170.0` GHA-Only Publication & OfficialCli Quota Qualification (`#1069`, `#1070`, `#1398`, `#1573`, `#1890`)

- **Live release-binary verification**: Qualifies the published `v0.170.0` controller binary (`decapod-aarch64-apple-darwin.tar.xz`, `sha256:d069aa0070e38f7d37281d94e1b4450c020e8dcac5dfadb63301f9d453d40777`) on a fresh isolated workbranch against accepted `master` (`6fc80eae9`) using the GitHub Actions-only carrier (`validation_buildkite_preflights = false`, `validation_github_actions_preflights = true`) with authenticated `OfficialCli` ETag/304 quota pacing (`src/decapod/core/snapshot_provider/github_quota.rs`) and redundant polling reduction (`src/decapod/core/snapshot_provider/automatic.rs`), refreshing release-bound generated entrypoints, `Dockerfile.decapod`, and `.manifest.json` to `0.170.0`.

## Calibrated Claims, Honest Causal Attribution & Governing Question Continuity (`#2023`, `#2024`, `#2025`)

Decapod should help agents state what they know at the strength the evidence supports. A claim carries its knowledge status and the receipts that support it; a hypothesis becomes a fact only when new admissible evidence arrives. Causal explanations must respect chronology, scope, and the exact metric observed, and must say "cause unknown" when the decisive observation is missing. Long support threads keep the user's governing question in view across compression, handoff, and restart, so agents answer it, state their limits, or stop, instead of looping or drifting. The `#2010` held-out benchmark adds a measured gate: optional counterexample production is only worth enabling when it improves outcomes within an explicit budget.

- Repository signal fingerprint: `generated`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (288 files), `tests/` (300 files)

## Cloud contributor admission and interactive login

A repository administrator configures Cloud once and preauthorizes the repository’s contributors. An authorized contributor can clone it and start work with their own GitHub identity. A contributor who needs a grant is directed to their administrator.

## Carry the recorded request across continuation (#1367)

An agent resuming a task keeps the original request when its approved plan
and matching instruction lineage agree. A conflicting resume hint is
surfaced for the existing intent reconciliation flow.

## Task scope during an upstream merge

An agent can incorporate the accepted upstream branch during an owned task while the scope check continues to evaluate changes made by the task.

## Recover temporary GitHub artifact reads (#2076)

A transient read failure during source-proof collection can retry the exact
artifact within the original budget. The workflow attempt and proof remain
bound to the same candidate.

## Negotiate an implemented MCP revision (#2074)

An MCP client that offers a newer revision can continue when it supports the
server's newest implemented revision. A supported offer is echoed exactly.

## Task creation and provenance continuity

Decapod commits a local task and its original commitment together. Recovery establishes a missing commitment from durable source evidence while preserving the actual task history.

## Managed branch topics (#2075)

A task can keep its canonical branch subject while using an ordinary
hyphenated topic. Readiness still verifies the actual task and custody.

### Local session lease reconciliation

A Local task released by session expiry or explicit revocation loses its exclusive lease. Checkout-scoped expiry preserves the live claims of peer checkouts.

## Local advisory context freshness (#2051)

Local context expires at the next effective boundary of an in-scope
decision, preference, or lesson when that boundary comes before its
existing expiry. A calendar boundary preserves advisory status.

## Exclusive claim recovery through RPC (#2048)

An authenticated RPC caller can attempt an exclusive TODO claim and receive
the existing custody outcome. A denied claimant can use the scoped recovery
guidance to pursue complementary work under its own claim.

## Report verified draft publication (#1989)

A successful GitHub publication tells the caller when the verified pull request
is still a draft, so the caller can identify the next delivery step from the
publication result.

## Preserve governed work through temporary Cloud unavailability and recovery (#2163)

An already authorized Cloud repository preserves its committed Cloud backend,
repository identity, and valid session state across temporary service
unavailability, maintenance windows, and recovery. Temporary Cloud failure
never forces new enrollment, repeat purchase, project re-selection, silent
local SQLite fallback, or unsafe mutation replay. CLI and RPC diagnostics
distinguish resource limits, authorization/authentication denials, temporary
service unavailability and maintenance, retryable reads, state conflicts, and
unknown mutation outcomes requiring authoritative readback.

### Cloud account commands

Cloud organization administrators can inspect limits, enroll repositories, and read organization state through the existing CLI and RPC interfaces. Repository enrollment can hand the user to browser signup when the provider credential is absent.

## Machine-adjudicated repository contract transitions and elimination of ceremonial human gates (#2294, #1949)

Decapod enforces the foundational authority model across the autonomous engineering lifecycle: **session establishes operational authority, intent establishes purpose, custody establishes ownership of execution, trajectory establishes continuity, proof establishes admissibility, and the kernel enforces invariants.** No secondary mandatory human authorization layer (WebAuthn, Touch ID, passkeys, approval links, hand-signed receipts, manual CLI ceremonies, or Decapod-imposed maintainer PR-review ceremonies) sits inside the governed engineering loop. Repository proof contract transitions under `repo.pr-readiness.v1` are deterministically, non-circularly machine-adjudicated while preserving `#2043` independent accepted reference authority, exact-scope session custody, `#1776` kernel security invariants, and externally enforced access boundaries.

## Falsifiable, Outcome-First Engineering Doctrine and Targeted Constitution Retrieval (#2400)

Strengthens Decapod's embedded engineering Constitution (`assets/constitution.json`, v3.1.0, 241 nodes) across 11 existing doctrine and methodology nodes (`core/ENGINEERING_EXCELLENCE`, `core/METHODOLOGY`, `methodology/TESTING`, `methodology/QA`, `methodology/PRODUCT`, `methodology/ARCHITECTURE`, `methodology/KNOWLEDGE`, `methodology/MEMORY`, `methodology/METRICS`, `methodology/RELEASE_MANAGEMENT`, `methodology/RESEARCH_PRODUCTION`) without expanding kernel authority or adding unconditional ceremony:

- **Risk-first vertical slicing, behavioral contracts, and detector qualification**: Reconciles risk-first falsification, terse-prompt intent preservation (`#2036`, `#2053`), explicit state/transition/precondition/postcondition/invariant/liveness and observable-refusal modeling, compositional seam assurance (`#2147`, `#2380–#2382`), targeted mutation testing with full denominators, epistemic separation of assurance classes (`#2046`, `#880`), reusable evidence-backed lessons (`#2045`, `#2401`), and durable recovery into succinct existing sections.
- **Authority preservation & targeted retrieval qualification (`tests/constitution_doctrine_2400.rs`)**: Preserves all 14 canonical binding identities and `constitution_admission::validate`, keeps all 10 updated doctrine nodes `binding = "advisory"` with zero synthetic `enforcement`/`claims` fields, preserves the 3 canonical `workspace.ensure` mandates, and qualifies 5 targeted CLI retrieval fixtures (`terse feature`, `state machine`, `UI regression`, `interrupted task`, `cross-module change`) within existing budgets while excluding unrelated corpus noise.

## Optional post-proof assessment and team publication policy

Teams may opt into `[laya] mode = "advisory"` to inspect a current assessment
with its own disposition and provenance. Runtime unavailability and budget-based
omission preserve the completed deterministic proof result. Teams opt into `[laya] mode = "required"` with the reviewed model manifest and
private runtime registration. Current deterministic proof remains mandatory;
only an affirmative Laya decision may permit an already-authorized PR step.
Rejection, abstention and missing/stale evidence retain repair/revalidation
instructions. Assessment never grants merge or release authority.

## Darkmatter repository backend (#2397)

Name the hosted Decapod backend Darkmatter in configuration, onboarding, CLI guidance and documentation. Local workspaces retain the existing default.

## Recover documentation drift after a scheduled PR denial (#2073)

Scheduled documentation checks should measure drift from the accepted revision
even when an earlier sync branch has diverged. Report a clean result, an
apply-ready patch needing governed recovery, or a same-repository PR covering
the exact drift. Preserve the orphan branch and the ordinary PR review path.

## Verify release-manager replacement pushes (#2080)

Constitution Sync needs a complete verification result when the release
manager replaces a branch. The event's prior release, current release, and
accepted source history determine which commit range the check can use.

## Cloud sign-in priority in workspace status

A fresh Cloud checkout presents sign-in as the prerequisite to claiming a task or creating a governed worktree.

## Complete evaluation denominators and timeout preservation through required gates (#2415)

Evaluation aggregation, required eval gates, `decapod validate`, and publication readiness must never silently drop timed-out, malformed, missing, pending, or unavailable judge outcomes from cohort denominators. Every failed or unresolved judge execution is persisted with full run/variant/plan provenance and retry history before returning an error, and required eval gates fail closed across both standalone checkouts and linked Git worktrees until complete, verified cohort evidence satisfies the gate criteria.

## Horizon-1 Foundations: Remote Todo Parity, Zero-Config Discovery, and Intent Intake (#2445, #2458, #2464)

Three foundational open-source capabilities strengthen Decapod's local-and-remote portability, zero-friction repository onboarding, and external work-item traceability without expanding kernel authority or weakening fail-closed boundaries:

- **Remote Todo Metadata Parity & Read-Only Remote `observe.*` Bridge (`#2445`)**: Tasks persisted through the Dactyl remote datastore preserve the full task metadata contract (`ref`, `component`, `depends_on`, `blocks`, `intent_anchor`) losslessly instead of dropping fields on remote backends, fail closed when a remote schema lacks those columns, and allow `observe.*` projections to inspect remote tasks through a bounded, strictly read-only remote adapter seam that emits explicit `BackendUnavailable` or `ScopeMismatch` diagnostics rather than returning silent empty vectors or falling back to local SQLite.
- **Zero-Config Committed-Tree Repository Discovery (`#2458`)**: Teams evaluating or onboarding any Git repository can run `decapod discover` (or read-only RPC `observe.discover`) with zero prior initialization, zero filesystem mutation, zero network egress, and zero execution of repository code. Discovery emits a deterministic, revision-anchored inventory (`decapod.discover.v1`) of languages, build systems, package manifests, CI workflows, IaC/deployment definitions, database migrations, API specs, declared `.env.example` key names (never secret values), and baseline static CBOM cryptographic algorithm occurrences, alongside non-destructive bootstrap configuration suggestions and an initial `decapod.causal-graph.v1` baseline seed.
- **Human-in-a-Pipeline Intent Intake & External Ticket Binding (`#2464`)**: External work items from GitHub, Jira, Linear, GitLab, Shortcut, ServiceNow, or direct prompt digests (`prompt:<sha256>`) bind into Decapod tasks via a canonical `decapod.intent.intake.v1` envelope carried on the task's `ref` field across both Local SQLite and remote backends. Every intake request passes through the mandatory prompt-safety gate fail-closed before any task is created, and outward verified status projection (`decapod.intent.proof-projection.v1`) remains a strictly read-only, non-authoritative artifact that requires explicit human-controlled publication rather than automatic forge writes.

## Commit-Throughline Causal SDLC Evidence Graph and Native Zero-Write Inquisition Engine (#2446, #2447)

Elevates Decapod's read-only evidence layer into a unified, bounded, commit-anchored causal graph (`decapod.causal-graph.v1`) and a physically zero-write 5-query Inquisition Engine (`impact`, `coverage`, `root_cause`, `delivery_chain`, `handoff`) serving autonomous agents and human reviewers without introducing a competing authority or secondary daemon:

- **One kernel, zero competing authority**: Every read-only causal graph projection, external observation row, and inquisition receipt sets `grants_current_readiness = false` (`CHECK(grants_readiness = 0)` enforced in SQLite DDL for `causal_edges` and `external_observations`). Observations describe context and provenance; only `decapod validate` establishes publication readiness.
- **Dual-hash commit-throughline anchoring**: `RevisionAnchor` supports both 40-hex SHA-1 and 64-hex SHA-256 commit anchors alongside optional `branch` and `tag`, rejecting malformed, abbreviated, or all-zero SHAs fail-closed and marking unanchored external runtime signals explicitly as `unanchored_sha`.
- **Epistemic honesty and zero fabrication**: `inquisition.impact` surfaces `unmapped_changed_paths` and `STRUCTURAL_OBSERVATION_ABSENT` blind spots rather than certifying zero impact; `inquisition.coverage` partitions targets into 6 explicit epistemic buckets with exact integer denominators and zero synthetic summary percentages; `inquisition.root_cause` enforces temporal feasibility, scope/metric discipline, traceable warrants, and explicit `CauseUnknown` abstention on missing or contradictory evidence; `inquisition.delivery_chain` grades all 8 end-to-end custody links independently and pins `first_broken_link`; and `inquisition.handoff` emits a zero-transcript `PortableContextBundle` v2 carrying intent, commit anchor, verified claims, open obligations, structured ADR rejected alternatives, unresolved assumptions, `lesson -> regression_task` closures, and LCM summary handles.
- **Local-first zero-egress boundary**: `decapod observe ingest` and `observe.ingest` RPC persist bounded, secret-redacted external observations locally with zero network egress, while hosted remote backends fail closed without silent SQLite fallback (delegating remote transport to the v2 observation transport contract in `DecapodLabs/dactyl#201`).

## Zero-Plaintext Secret Custody, Provider-Neutral Infrastructure Extensions, and Post-Quantum Compliance Packs (#2449, #2450, #2454)

Establishes Decapod's open-source security, infrastructure-extension, and post-quantum compliance custody contracts without locking the kernel to any cloud vendor, legacy secret vault, or unverified self-attested readiness claim:

- **Zero-plaintext secret reference registry and ephemeral confined leases (`src/decapod/core/secret_registry.rs`, `#2449`)**: Enforces `INV-ZERO-PLAINTEXT-SECRETS` across `decapod.secret.ref.v1` metadata registries so repositories carry only opaque locators, component/IaC/workload bindings, rotation/expiry rules, and least-privilege lease policies while rejecting embedded credentials, DSNs, PEM private keys, JWTs, static tokens, and raw `value` fields fail-closed. Confined `ActionClass::CredentialAccess` leases require OS container or Seatbelt/Seccomp isolation, tag `"credential_material"` flow taint, deliver bytes strictly via `oci_tmpfs0400` (`/run/decapod-secrets/*`, mode `0400`) or private inherited FDs with volatile zeroization and RAII auto-revocation, and run `CanaryRedactor` over stdout/stderr and workspace diffs to emit `ConfinementDenialCode::SecretCanaryLeakedInOutput` / `SecretCanaryLeakedInWorkspace` plus immediate emergency revocation on match.
- **Marketplace admission (#2764)** — A developer can inspect a plugin draft locally without gaining access to a Decapod project. For Marketplace releases, #2764 separates a listed release from permission for one GitHub user to install or run it. The kernel continues to operate without plugins. Authors and agents can tell whether a compatibility report inspected a declaration or compared a supplied file.
- **Provider-neutral infrastructure taxonomy, Universal Extension SDK, and governed delivery actions (`src/decapod/core/infra_taxonomy.rs`, `src/decapod/core/extension_sdk.rs`, `#2450`)**: Defines `decapod.infra.graph.v1` (8 canonical zero-secret primitives across compute, datastore, queue, edge/CDN, network, identity, secret-store, observability, and CI/CD anchored to dual-hash Git revisions), `decapod.infra.delta.v1`, `decapod.delivery-state.v1`, `decapod.release-train.v1`, and `decapod.delivery.action.v1` requiring `EnforcementMode::Enforced`, commit-anchored `decapod validate` proof, explicit approval, and independent post-action readback for `DeliveryRollback`, `FeatureFlagKillSwitch`, `SecretRotationTrigger`, and `ReleaseTrainPromote`. Ships `decapod.extension-manifest.v1`, `decapod.plugin.rpc.v1`, `wasm32-wasip2` and scrubbed stdio carrier contracts, default-deny HTTPS egress, unconditional `grants_readiness: false`, open Tier-1/Tier-2 read-only reference fixtures, and the `decapod ext verify` adversarial conformance harness.
- **Post-Quantum crypto-agility, zero-write CBOM, and offline Merkle compliance packs (`src/decapod/core/crypto_agility.rs`, `src/decapod/core/compliance_pack.rs`, `#2454`)**: Adds explicit `(sig_alg, hash_alg, kem_alg)` `decapod.crypto-agility.v1` descriptors across receipts, `org_overlay.rs`, `proof_carrier.rs`, `cloud_dpop.rs`, and extension manifests, native dual-hash Git commit anchors (`sha1` 40-hex and `sha256` 64-hex), pure-Rust NIST FIPS 202 `sha3_256`, hybrid classical + NIST FIPS 203/204/205 custody envelopes with an honest `PqSignatureBackend` boundary, deterministic zero-write `decapod.cbom.v1` repository posture inventory, and offline-verifiable RFC-6962-style Merkle `decapod.compliance_pack.v1` bundles across `soc2.v1`, `iso27001.v1`, `hipaa.v1`, `dora.v1`, and `eu_ai_act.v1` preserving truthful 5-state control verdicts (`satisfied | partial | unsatisfied | unobserved | not_applicable`) without fabricating satisfied controls on missing evidence.

## Federated Repo-Group Inquisition, Repo-Local Supply-Chain Provenance, Heterogeneous Agent Fleet Custody, and Tri-Mode Delivery Execution (#2448, #2451, #2455, #2457)

Extends Decapod's open-source local-first governance kernel across four cohesive multi-repository, supply-chain, workforce, and delivery boundaries while preserving strict per-repository custody and zero self-certification:

- **Federated Repository Groups & Cross-Repo Inquisition (`#2448`, `src/decapod/core/federation_group.rs`, `src/decapod/plugins/federation.rs`)**: Introduces deterministic TOML/JSON `decapod.federation.group.v1` manifests (with optional offline Ed25519-signed bundle parity), zero-egress read-only local discovery capturing independent per-repo `(repo_id, commit_sha, hash_alg, branch, tag, tree_sha)` watermarks with `atomic_global_snapshot: false` and explicit `unobserved`/`stale` disclosures, bounded `<= 4` hop read-only projections (`observe.group.convergence`, `observe.group.blast_radius`, `observe.group.lineage`), canonical `xrepo:<canonical_repo_id>:<kind>:<id>[@<sha256>]` provenance refs, and non-spoofing `CrossRepoReceiptRef` verification (`grants_downstream_readiness: false`).
- **Repo-Local Supply-Chain SBOM, Provenance & Runtime-Digest Verification (`#2451`, `src/decapod/core/supply_chain.rs`, `src/decapod/core/validate.rs`)**: Introduces zero-egress static inventory over `Cargo.lock`, `go.sum`, `package-lock.json`, and `Dockerfile` pins (`supply_chain.sbom.v1`), SLSA/in-toto/Sigstore + `KernelExecutionWitness` envelope verification (`supply_chain.provenance.v1`), runtime-digest verification (`supply_chain.runtime_digest.v1` / `supply_chain.runtime_binding.v1`) enforcing a non-collapsing 7-state taxonomy (`unverified_source_only`, `lockfile_sbom_only`, `build_witnessed`, `slsa_cosign_verified`, `runtime_digest_matched`, `runtime_drift_detected`, `runtime_unobserved`), bounded `<= 256 KiB` observation units (`observe.supply_chain`), and opt-in `.decapod/config.toml` `[supply_chain]` validation gates.
- **Heterogeneous Agent Fleet Custody, Drift Receipts, Dispute Arena & Zero-Transcript Handoffs (`#2455`, `src/decapod/core/fleet_workforce.rs`)**: Introduces harness-agnostic `FleetPresence` projections (`decapod.fleet-projection.v1`), explicit `ContextCapsuleDriftReceipt` (`decapod.context-capsule-drift.v1`) detection across base-commit, living-spec, policy, and interface changes, an anti-flattening `FleetDispute` arena preserving all conflicting claims/leases/counterexamples until independent execution or scoped human adjudication, bounded `<= 256 KiB` zero-transcript `decapod.handoff-envelope.v2` compilation/verification with atomic `Yielded` lease-generation fencing and narrowed `DelegationGrant`, and proposal-only `decapod.postmortem.v1` generation.
- **Tri-Mode Delivery Policy, Lifecycle Hooks & BYO-Tooling Executor Contract (`#2457`, `src/decapod/core/delivery_execution.rs`)**: Introduces `decapod.delivery.policy.v1` supporting fail-closed `observe_only` default (`DELIVERY_EXECUTION_DISABLED`), `operator_governed_execute` (authorized RBAC/step-up human operators + unexpired exact-SHA `decapod validate` proof + `action.admit`), and `autonomous_hook_delivery` (signed idempotent `decapod.delivery-hook.v1` envelopes with instant kill-switch fallback to `observe_only`), alongside the provider-neutral 5-verb BYO executor contract (`decapod.delivery.executor.v1`: `observe`, `plan`, `execute`, `abort_or_rollback`, `readback`), ambient secret scrubbing, fail-closed `unknown_outcome` readback reconciliation, and hash-chained `decapod.delivery.receipt.v1` ledgers (`grants_readiness: false`).

## Verification Depth Envelopes, Data Governance & Neutral Metering, Principal Identity/Authz, and Evidence-Backed Maturity Scorecards (#2452, #2453, #2456, #2459)

Extends Decapod's open-source local-first governance kernel with four decoupled, zero-write read/verify contracts that replace subjective self-reported engineering checklists and opaque binary pass/fail signals with deterministic, exact-integer, cryptographically digested proofs without weakening `decapod validate`'s exclusive ownership of publication readiness (`grants_readiness: false`):

- **Verification depth envelopes & AI/ML artifact lineage gates (`src/decapod/core/verification_envelopes.rs`, `#2452`)**: Adds `decapod.verification-envelope.v1` spanning exact-integer flakiness budgets (`verify_envelope.flakiness.v1` with retry anti-masking `flaky_pass_on_retry` and Wilson 95% CI commit-correlation classification), mutation/fuzz depth (`verify_envelope.mutation_fuzz.v1`), hardware-pinned statistical performance regressions (`verify_envelope.perf.v1`), and 5-state non-collapsing Chaos/DR freshness (`verify_envelope.chaos_dr.v1`: `Verified | Stale | Failing | Unobserved | NotApplicable`). Adds `decapod.ai-lineage.v1` anchoring models, prompts, datasets, vector indexes, agent workflows, and eval cohorts to commit SHAs and SHA-256 digests while forbidding silent model routing (`silent_model_routing: false`), auto-promotion (`auto_promotion_enabled: false`), mutable floating tags, stale vector indexes, and authoritative LLM-as-judge promotion (`KnowledgeStatus::InferredHypothesized`).
- **Schema-evolution proofs, metadata-only PII/egress governance & neutral commit-correlated resource metering (`src/decapod/core/data_metering.rs`, `#2453`)**: Adds static compatibility classification for SQL, Protobuf, OpenAPI 3.x, JSON Schema, and GraphQL diffs (`AdditiveSafe | BreakingWireOrLock | UnknownRequiresReview`) with fail-closed approval/backup/expand-contract obligations; metadata-only `.decapod/data-catalog.toml` / `[data_governance]` PII classification and sink/egress taint auditing (`data_lineage.privacy_map.v1`, `row_sampling_performed: false`); and vendor-neutral exact-integer (`u64`/`u128`, zero floats, zero commercial pricing) commit-correlated resource metering (`decapod.resource-metering.v1`) ingesting FOCUS 1.0 usage feeds while preserving `Measured | EmptyDenominator | Incomplete | Unobserved` honestly.
- **Human & Non-Human principal contract, compositional RBAC/ABAC/ReBAC & bidirectional federation (`src/decapod/core/principal_authz.rs`, `#2456`)**: Differentiates `Human` (federated IdP/SCIM, local developer, external auditor) vs `NonHumanAgent` vs `Workload` principals (`decapod.principal.v1`) enforcing `zero_static_keys: true`, short-lived leases, monotonic revocation epoch fencing across delegating humans, compositional fail-closed default-deny `RBAC + ABAC + ReBAC` evaluation (`Allow | Deny | AbstainRequiresAuthority`) with peer-approved JIT/break-glass elevation and separation of duties, plus zero-secret bidirectional OIDC/SAML/SPIFFE/X.509 federation claim validation (`decapod.federation.claims.v1`).
- **Evidence-backed engineering maturity scorecards & declarative rubrics (`src/decapod/core/scorecard.rs`, `#2459`)**: Evaluates declarative 7-domain production-readiness rubrics (`decapod.scorecard-rubric.v1` -> `decapod.scorecard.v1`) strictly from cryptographically digested observed evidence with exact integer ratios (`pass/total`, `"unobserved (0/0)"` with zero synthetic percentages on empty denominators), strict min-tier group ceiling (`Failing < Unobserved < Bronze < Silver < Gold < Platinum`), zero repository mutations, and advisory-only `grants_readiness: false`.

## Pre-Merge Counterfactual Simulation, Policy-Bounded Autonomous Maintenance, Formal Proof Lane, and 30-Year PQ Archival Custody (#2460, #2461, #2462, #2463)

Completes Decapod's open-source 24m–36m roadmap with four deterministic, local-first governance kernels that preserve strict epistemic honesty, zero-bypass validation authority, and offline verifiability:

- **Pre-merge counterfactual impact & what-if simulation (`#2460`, `src/decapod/core/counterfactual_sim.rs`)**: Enables engineers and agents to simulate proposed diffs, SQL migrations, IaC edits, secret/IAM changes, and dependency bumps over physically zero-write snapshots (`decapod observe simulate`, RPC `inquisition.simulate`) without mutating working trees, Git refs, or `.decapod/data`. Every `decapod.simulation-report.v1` output is explicitly labeled `CounterfactualEstimate` (`authoritative: false`, `grants_readiness: false`, `bypasses_decapod_validate: false`, `mutates_repository: false`) with integer basis-point scores/bounds and mandatory `unobserved_disclosures`.
- **Policy-bounded autonomous maintenance programs (`#2461`, `src/decapod/core/maintenance_program.rs`)**: Defines declarative `decapod.maintenance-program.v1` contracts and fail-closed policy evaluation (`decapod govern maintenance`, RPC `maintenance.evaluate`) across `CveRemediation`, `FlakyTestQuarantineAndFix`, `IacDriftReconciliation`, and `PqCryptoMigration`. Enforces exact-integer `u64`/`u128` budgets, canonical repository-relative path allowlists, monotonic retry ceilings, consecutive-failure and stale-baseline circuit breakers, complete causal lineage, mandatory `decapod validate` proof gates, and the non-negotiable `auto_merged: false` invariant.
- **Formal verification & machine-checked proof lane (`#2462`, `src/decapod/core/formal_proof.rs`)**: Elevates machine-checked formal proofs (`Kani`, `TLA+`, `Verus`, `Lean`, and `PropertySymbolic` backends under `VerifyLaneClass::FormalProof`) to canonical `decapod.formal-proof.v1` proof carriers anchored to `(repo_id, commit_sha, hash_alg)` and guarded-file SHA-256 digests (`decapod govern formal verify`, RPC `verify.lane.formal`). Enforces 5-way `FormalVerificationOutcome` honesty (`Unproven`, `CounterexampleFound`, `ProofObligationDischarged`, `SolverTimeout`, `SolverUnavailable`), automatic invalidation to `Unproven` when guarded files drift, and deterministic counterexample ingestion into `core::counterexample::BoundedCounterexampleInput` without bundling external solver binaries.
- **Federated post-quantum attestation exchange & 30-year archival custody sealing (`#2463`, `src/decapod/core/pq_archival_seal.rs`)**: Establishes open, vendor-neutral `decapod.federated-attestation.v1` selective-disclosure envelopes and `decapod.archival-seal.v1` custody seals (`decapod attest publish|verify-upstream|renew`, RPC `attest.verify_upstream`) combining native offline `Ed25519` (`ring`) verification, NIST FIPS 203/204/205 (`ML-KEM`, `ML-DSA`, `SLH-DSA`) hybrid custody descriptors, dual Git SHA-1/SHA-256 commit anchors, selective-disclosure Merkle roots, and append-only hash-chained archival renewals across 10–30+ year horizons without rewriting `genesis_payload_sha256`.

## Full-Payload, Session-Bound Ed25519 DPoP Request Signing & Dactyl Transport Handoff (#2041)
Extends Decapod's enrolled per-device Ed25519 DPoP signer, host container signer broker, deterministic request verifier, and Decapod-to-Dactyl transport boundary so every protected Cloud request carries one fresh cryptographic proof bound to the active human-authenticated device session and the exact finalized outbound HTTP request, with zero static client secrets and zero new Cargo dependencies:
- **Full finalized request binding (`src/decapod/core/cloud_dpop.rs`, `DpopRequestIntegrity`)**: Preserves mandatory RFC 9449 DPoP claims (`htm`, `htu`, `ath`, `iat`, `jti`, `nonce`, `aud`) and adds the versioned `decapod_req` v1 application extension (`version: 1`, `target_sha256` covering canonical target + exact serialized query, `body_sha256` covering exact serialized outbound body bytes including empty bodies, and optional immutable repository `scope`), matching `dactyl-db 0.29.0` (`RequestProofIntegrity`, companion public contract Dactyl `#167`) byte-for-byte.
- **Least-authority local & container signing (`DeviceDpopSigner`, `ContainerBrokerDpopSigner`, `src/decapod/core/container_signer.rs`)**: Constrains signers to exact normalized origin, immutable repository scope, active session `ath`, and finalized `decapod_req` digests so neither agents nor containers can sign foreign origins, swap repository scopes, substitute another user's session token, or extract private key material.
- **Fail-closed anti-downgrade with preserved bootstrap & offline flows (`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_proof.rs`, `src/decapod/core/dactyl.rs`)**: Refuses unsigned `Bearer` downgrade or silent fallback when targeting `FIRST_PARTY_CLOUD_ORIGIN` (`https://api.decapodlabs.ai`), active `dpc_at_` device sessions, or strict DPoP mode (`CloudAuthErrorCode::DeviceProofRequired`), while preserving existing working first-login OAuth/PKCE bootstrap routes and local/offline SQLite operation. Client and loopback wire tests verify Decapod→Dactyl proof construction and refusal semantics; independent hosted server enforcement remains separately scoped.

## Bounded Hosted-Runner Capacity Retry Recovery for GitHub Actions Preflights (#2069)
Preserves mandatory `Golden Vectors (macos-latest)` and all required platform checks while recovering deterministically when GitHub-hosted runner capacity cancels a queued job before any runner acquires it:
- **Strict unacquired-runner distinction (`src/decapod/core/snapshot_provider/github_artifacts.rs`, `src/decapod/core/snapshot_provider/automatic.rs`)**: Distinguishes unacquired GitHub-hosted capacity cancellations (`status == "completed"`, `conclusion == "cancelled"`, `runner_id == 0`/absent, empty `runner_name`, `0` executed steps, non-`self-hosted`) from genuine failures, post-acquisition cancellations (`runner_id != 0`, non-empty `runner_name`, or `steps.len() > 0`), and mixed failures containing any real failing or acquired-cancelled job. Only pure unacquired capacity attempts are eligible for bounded retry; genuine and mixed failures fail closed immediately without masking real test failures.
- **Exact-candidate bounded retry & fail-closed exhaustion (`src/decapod/core/snapshot_provider/read_authorization.rs`, `src/decapod/core/external_action.rs`, `src/decapod/core/validation_runtime/snapshot.rs`, `src/decapod/plugins/verify.rs`)**: Rechecks cancellation/deadline, accepted target (`STALE_ACCEPTED_BASE`), and remote candidate binding before every bounded backoff rerun (`DEFAULT_MAX_HOSTED_RUNNER_CAPACITY_RETRIES = 3`, ceiling `10`), issues a sealed exact-run `POST /actions/runs/{run_id}/rerun` under `ExternalCapability::PreflightRetry` so every attempt maintains single-attempt custody binding, persists complete attempt/queue-time custody (`github-runner-capacity-retries.json`), and fails closed with typed `HOSTED_RUNNER_CAPACITY_EXHAUSTED` and actionable `ValidationGuidance` when retries are exhausted—never admitting unexecuted jobs as passed.

## Two-Step CI `musl-publication` Timeout Admission (`#2487`, Step 1)
Prevents false CI cancellations on `ubuntu-latest` runners after `v0.194.0` compile-time growth without weakening any required check or bypassing Decapod's reviewed-workflow controller contract:
- **Step-1 controller admission (`src/decapod/core/readiness_profile.rs`, `tests/fixtures/ci_musl_timeout_2487.patch`, `src/decapod/core/readiness_profile/tests.rs`, `tests/source_ci_profile_policy.rs`)**: Admits the exact path-bound next-hop `.github/workflows/ci.yml` SHA-256 digest `MUSL_TIMEOUT_WORKFLOW_DIGEST` (`sha256:35d8a88dd14c6afeb76c58421a43e4be7fb1c96b16cba2cf25b51399fdaa86d6`) corresponding to raising `musl-publication` `timeout-minutes` from `20` to `40` while leaving `.github/workflows/ci.yml`, `assets/tools/source_ci_profile.rs`, and `.decapod/config.toml` untouched in Step 1. Preserves `ConsumerProof::Separate`, every required obligation, and fail-closed rejection on unreviewed workflows or mismatched paths; live Step-2 activation applies `tests/fixtures/ci_musl_timeout_2487.patch` and reconciles `proof.required_profile.reviewed_sources_digest` after this controller prerequisite ships.

## Knowledge Feedback Attribution, Pre-Truncation Conflict Preservation, and Scope Canonicalization (#2493)
Ensures that bounded knowledge retrieval and engineering lesson resolution never make uncertain guidance look settled, never misattribute result-set exposure as entry-level harm, and never let repeated scope labels outweigh independent project evidence:
- **Unified exposure-vs-feedback attribution (`src/decapod/plugins/knowledge.rs`)**: Both `resolve_context` and `resolve_applicable_lessons` apply one shared attribution rule (`apply_retrieval_feedback_event`). Empty, wildcard, or ambiguous multi-entry `used_ids` never fall back to `returned_ids` and instead remain tracked separately as `unattributed_feedback`. Repeated IDs within one event count once, out-of-result IDs absent from non-empty `returned_ids` are ignored, explicit per-item ratings (`item_ratings`) are preserved separately without double counting, legacy persisted feedback events replay cleanly without rewriting history, and two distinct explicitly attributed `hurt` events still trigger `negative_retrieval_bias` while feedback never elevates advisory records to repository policy.
- **Pre-truncation conflict detection, scope canonicalization, and strict byte bounds (`src/decapod/plugins/knowledge.rs`)**: `resolve_applicable_lessons` enforces status, provenance/secret safety, expiry, external-advisory opt-out, negative-scope, and path-boundary scope matching before ranking or conflict detection. Applicability scopes are canonicalized and deduplicated (`trim().to_ascii_lowercase()`) at both admission and read time so exact, whitespace-varied, case-varied, and legacy persisted duplicate scopes cannot inflate relevance scores or duplicate conflict entry IDs, while bare suffix-only filenames cannot spoof full paths. Conflicts across eligible active alternatives are computed before `max_results` and `max_capsule_bytes` trimming, advisory entries never veto binding `ApprovedPolicy`, serialized response size (including capped omitted diagnostics and compact conflicts) stays strictly within budget with explicit `coverage_incomplete` disclosure, and outputs remain invariant to insertion order.

## Protected Required-Case Regression Visibility and Immutable Observation-to-Verdict Binding (#2495)
Prevents aggregate pass-rate swaps, post-aggregation verdict swaps, mutated run observations, and missing plan artifacts from hiding regressions on explicitly protected evaluation cases while preserving plain aggregate sampling workflows and `#2415` timeout semantics:
- **Opt-in protected required cases (`src/decapod/plugins/eval.rs`)**: Repositories may explicitly freeze `required_cases` (case identity, fixture version, criterion version, input digest, planned repetition slots, and `independent_criterion` enforcement) and optional `policy_version` on `EvalPlan` without altering plain aggregate sampling plans. Retries (`--supersedes-run-id`) preserve historical attempts on their original slot without inflating planned coverage, and missing required cases cannot be masked by unrelated repeats. Any required-case regression, shared baseline+candidate failure, failed independent deterministic criterion (which a passing judge cannot override), incomparable metadata, or unresolved slot fails aggregation, `eval gate`, `validate_eval_gate_if_required`, and `verify_eval_gate_for_publish` while naming the exact case and evidence references deterministically regardless of ingestion order.
- **Immutable observation-to-verdict cryptographic binding & fail-closed live recheck (`src/decapod/plugins/eval.rs`)**: Every `EvalRun` computes an immutable `observation_digest` over its run identity, status, failure reason, timing/cost, `trace_hash`, deterministic criterion outcome, and frozen metadata, independent of mutable verdict pointers. Identical `ingest-run` redelivery is idempotent, whereas materially changed observations under the same logical slot archive prior state in `observation_history`, preserve `verdict_history` and prior traces, and detach active `verdict_ref` so prior passing verdicts cannot be inherited or replayed as `idempotent_replay: true`. `EvalAggregate` binds a canonical sorted per-run `evidence_manifest` digest so post-aggregation case swaps with identical pass counts fail live recheck, and missing plan or run/trace artifacts fail closed with `EVAL_EVIDENCE_UNAVAILABLE` unless a verified self-contained portable snapshot proves equivalent scope.

## Hardened Dependent Proof Invalidation, Offline Adopted-Decision Reverse Trace, and Semantic Inventory Qualification (#2492, #2494, #2277)
Closes three interrelated gaps across Decapod's proof adjudication, offline decision lineage, and release-bound semantic storage contract without adding a new database, graph engine, network requirement, or fifth invariant:
- **Withhold current proof credit for missing, conflicting, materially drifted, or defect-impacted dependency bindings (`#2492`)**: Ensures that at an unchanged candidate commit (`HEAD`), missing dependency coverage, conflicting un-superseded revisions (in any delivery order), material revision/digest drift, or an open blocking defect targeting a bound dependency (even from another `originating_obligation_id`) never falsely grants `still_applicable_proofs` or `CurrentProven`. Separates `MissingDependencyCoverage`, `ConflictingDependencyRevision`, `MaterialDependencyDrift`, and `OpenBlockingDefect`, enforces 100% permutation invariance with explicit authorized supersession precedence over input order, prevents `TrajectoryArtifact::canonicalized()` from silently discarding distinct same-ID `dependent_proofs` or `defect_dispositions`, and wires dependency invalidation into cold continuation (`reconstruct_cold_continuation_snapshot`) and supervisory re-entry (`observe.supervisory`).
- **Offline adopted-decision-version reverse trace without task IDs (`#2494`)**: Enables authorized cross-session repository decision adoption and supersession (`D1 -> D2`) while keeping local documents and external search results strictly advisory (`authority_class = "advisory"`, `creates_adoption = false`) and keeping upstream edits, title-only edits, duplicate feedback replays, and upstream visibility loss distinct from local revocation. Provides a strictly read-only, bounded reverse trace starting solely from `(decision_id, decision_version)` with zero task IDs supplied that identifies the exact bound checks and dependent obligations, separates evaluated software `(commit_sha, tree_sha)` from governance revisions, preserves historical `D1` passes, marks dependents `reassessment_required` rather than fabricating test failures, shows actual `D2` failure only once independently observed, enforces partial-page/truncated-scan/out-of-order replay guards (`can_conclude_no_dependents = false` on any incomplete search), and returns the smallest actionable discrepancy plus canonical `source_ref` directly in `recovery_plan.rs`, `supervisory.rs`, and `decapod observe supervisory --format json`.
- **Release-bound semantic inventory & reverse-traversal contract update (`#2277`)**: Reconciles `docs/datastore-v2/logical_contract_v1.json` against the live `v0.194.1` (`20085bec8`) 38-table SQLite catalog (including lazily initialized `causal_edges` and `external_observations`), annotates every relationship with traversal directionality (`reverse_traversable | directional_only | unsupported`), granularity, effective-time coordinates, and pagination/coverage disclosures, qualifies both `#2394` source-led reverse provenance and `#2494`'s 5-step adopted-decision chain (`external_source_version -> retrieval -> explicit_repository_adoption -> bound_check -> dependent_obligation`) with explicit `unsupported_hops`, preserves `cloud_support != "implemented_operational"`, and verifies renamed paths, duplicate blobs, same-name sources, citation-only tasks, and paginated omissions via executable conformance tests.

## Provider Handoff with Independent Enforcement Evidence and Complete Revocation Coverage (#2145, #2483)
Extends Decapod's local-first security and enterprise authentication contracts so second consumers can reproduce historical verdicts offline from durable state alone, denials never falsely imply enforcement, root-only (`R0`) key succession works without preloading successor keys, and enterprise revocation checks never mistake absent or regressed observations for valid authority:
- **Three-way post-denial reconciliation & boundary honesty (`#2145`, `src/decapod/core/action_admission.rs`)**: Holds a fixed `AdmissionVerdict::Deny` distinct across `ReconciliationStatus::DeniedWitnessedNonEffect` (independent witness of refusal and bounded non-effect), `ReconciliationStatus::DeniedUnobservedEvidence` (denial recorded without independent enforcement observation; denial alone never proves enforcement), and `ReconciliationStatus::DeniedEffectOccurredBreach` (witness or independent kernel readback shows the prohibited effect occurred despite denial). Attaches explicit `BoundaryObservabilityScope` (`decapod.boundary-observability.v1`, linking released `#2031`, `#2043`, `#2457` alongside the truthful unreleased status of `#2484` on `v0.194.1`/`origin/master`) and `ResidualTrustAssumptions` (`decapod.residual-trust-assumptions.v1`, identifying complete accepted-authority collusion and lost recovery-root `R0` limits without presenting quorums, signatures, or audit trails as capture guarantees or installing another universal operator root).
- **Root-only (`R0`) archival succession, 5-layer separation, conflicting issuers & freshness separation (`#2145`, `src/decapod/core/pq_archival_seal.rs`, `tests/action_admission_2031.rs`, `tests/wave6_pinnacle_roadmap.rs`)**: Bootstraps multi-link succession (`R0 -> R1 -> R2`) from `R0` alone via signed `AuthoritySuccessionCertificate` records under previously accepted amendment rules; separates all five verification layers (`seal_integrity`, `issuer_eligibility`, `scoped_delegation`, `policy_adjudication`, `observed_enforcement`); rejects authentic out-of-scope signers, scope broadening by delegates, self-authorizing amendments, unauthorized source names even for semantically equivalent rules, and `R1` attempts to rewrite `R0` history; preserves dissent, challenge, and forward-only authorized corrections with effective times; evaluates conflicting valid issuers order-independently (`[A, B] == [B, A]`) while keeping unrelated local work available; and keeps offline historical portability (`HistoricalPortabilityStatus::ReproducibleOffline`) strictly separate from current active enforceability (`CurrentEnforceabilityStatus`) across offline expiry and out-of-order stale reconnects.
- **Complete, fresh, non-regressed principal & delegator revocation coverage (`#2483`, `src/decapod/core/enterprise_auth.rs`, `tests/enterprise_auth_effective_config_2483.rs`)**: Fails closed when authoritative revocation feeds omit the session subject (`REVOCATION_SUBJECT_COVERAGE_MISSING`), omit the delegating human on delegated sessions (`REVOCATION_DELEGATOR_COVERAGE_MISSING`), or carry regressed epochs or stale `observed_at_epoch` timestamps (`REVOCATION_COVERAGE_STALE_OR_REGRESSED`), forbidding unscoped scalar fallbacks from silently masking missing per-subject entries when subject-scoped maps are present or required.

## Instance-Owned Path Preservation & External Configuration (#2601, #2602)
Enables template-derived repositories to declare instance-owned paths and external TOML configuration files in `.decapod/config.toml` so application upgrades refresh distributed files while preserving local data, local settings, modes, and absence verbatim—without granting external TOML files any governance authority or embedding application-specific path literals in the Decapod kernel.

## Cross-Principal Peer Collaboration Through Shared Governed State Without a Manager (#2681)
Qualifies decentralized multi-principal collaboration over Decapod's existing daemonless, repo-native governance kernel so independently authorized principals and heterogeneous agent sessions can coordinate complementary slices toward one accepted outcome without introducing a central scheduler, broker, global transcript, peer-to-peer authority service, or mandatory planner/manager seat:
- **Authenticated sender enforcement on shared-state writes (`src/decapod/lib.rs`, `src/decapod/core/todo.rs`, `src/decapod/plugins/federation.rs`, `src/decapod/core/obligation.rs`)**: Closes forged-sender and wrong-password silent auto-acquire gaps so explicit mismatched session credentials and spoofed `--agent`/`--actor` flags fail closed (`INVALID_SESSION` / `AGENT_IDENTITY_FORGED`), while `todo comment` and `obligation add` record the authenticated session actor.
- **Delegation withdrawal & revocation fencing (`src/decapod/core/effective_grant.rs`)**: Persists `task.delegation.revoke` events in the canonical `events` table (`events::TODO`) and monotonically fences target and descendant grants with `GrantRejectionReason::DelegationRevoked`.
- **Non-authoritative peer handoffs, concurrent gap reconciliation, composed verification, and cold-session durability (`src/decapod/core/peer_collaboration.rs`)**: Persists bounded `ScopedPeerRequest` proposals (`peer.request.propose` / `peer.request.withdraw`), concurrent `PeerGapProposal` reconciliations (`peer.gap.propose`), exact `(composed_head_sha, composed_tree_sha)` composed integration verdicts (`evaluate_composed_integration`), and epistemic impossibility/blocked records (`peer.obligation.impossibility_claim` / `peer.obligation.blocked`), ensuring proposals or knowledge notes never create custody, rewrite intent, widen scope, grant authority, or satisfy checks, green local checks alone never discharge broken or behavior-omitting composed integration, unsubstantiated impossibility claims downgrade to non-discharging hypotheses, and substantiated explicit `blocked` dispositions remain unresolved across cold session replacement.

## Governed Scientific Research Harness Qualification & Architectural Independence Monograph (#2856, #2857)
Establishes Decapod's general computer science theory of architectural independence and empirical research qualification posture without introducing upstream coupling into third-party research harnesses or conflating execution completion with scientific claim validity:
- **OpenResearch governed harness qualification (`docs/research/openresearch-harness/qualification-report.md`, `qualification.v1.json`, `#2856`)**: Inspects the pristine upstream fork `alexhraber/OpenResearch` (`v0.3.0`, commit `98dc88ba81467a23c8443ae65d7b98b6768fc9d0`, zero upstream modifications) and defines six governed research lifecycle contracts separating local run tracking (`crates/runs`) from commit-anchored governance proofs, scientific claim validity, verifiable citation provenance, selective-disclosure publication admission, and negative-result preservation. Separates `alexhraber/OpenResearch` from Decapod Labs' canonical public research corpus (`https://github.com/DecapodLabs/research`) and keeps OpenComputer (`#2855`) explicitly marked `planned_not_executed`.
- **Authority Is Not Intelligence monograph (`docs/research/authority-independence/`, `DL-RES-002`, `#2857`)**: Establishes the general computer science architectural theory of four-plane independence across Intelligence (`I`), Execution (`X`), Knowledge (`K`), and Authority (`Phi`) and governance invariance under computational substitution, distinct from `DL-RES-001` (*Accountable Agentic Engineering: Architectural Foundations of Cognitive Coherence in Autonomous Systems*, December 2026; superseding preserved July 2026 archival v1 *Intent, Custody, Trajectory, and Proof*, `DecapodLabs/accountable-agentic-execution`). Strictly separates non-controlled routine heterogeneous engineering observations (OpenCode, Antigravity, Codex, Pincher `v0.3.1`, `openai/codex#65305`, `omnigent-ai/omnigent#19237`) from controlled SHA-256-anchored qualifications (`#2693`, `#2694`, `#2703/#2704`, `#2239`, Memoria `#212/#182/#172/#170/#138`), preserving unavailable telemetry (`codex exec` USD cost, `agy` usage), negative overhead trade-offs (`4.43x` cost / `9.05x` tokens / `5.59x` time on trivial fixtures), early prototype anomalies, and open closure gates (`#2694`, `memoria#212`, `memoria#182`).

## Fail-Closed Session JSON Delivery, Honest Layer-3 Override Status & Aggregated Structural Preflight (#2949, #2950, #2951)
Eliminates three empirically observed DX and fail-closed honesty gaps discovered during end-to-end `DL-RES-008` qualification and governed publication:
- **No stranded passwordless JSON sessions (`#2949`):** `decapod session acquire --format json` (when creating a fresh session) and `decapod session renew --rotate --format json` fail closed with `SESSION_PASSWORD_DELIVERY_REQUIRED` whenever no explicit secret delivery path (`--password-stdin`, `--password-file`, or `DECAPOD_SESSION_PASSWORD`) is configured, preventing ephemeral secrets from being persisted and discarded.
- **Honest Layer-3 override status (`#2950`):** `org_overlay::resolve_authority_chain` aligns with `#2832` (`assets::is_unmarked_override_content`) so an authored `.decapod/OVERRIDE.md` missing `CHANGES ARE NOT PERMITTED ABOVE THIS LINE` reports `status = "unmarked_inactive"` with an actionable boundary-marker note instead of `"active"`.
- **Single-pass structural preflight diagnostics (`#2951`):** `project_specs::verify_publication_spec_reviews`, `workspace::collect_fast_structural_readiness_errors`, and `emit_fast_fail_structural_gate` report all missing/stale canonical spec reviews and all independent fast-fail structural blockers together with typed blocker codes (`GOVERNANCE_CHECKPOINT_MISSING`, `NEEDS_PLAN_APPROVAL`, `SPEC_REVIEW_DECISION_REQUIRED`, `SPEC_REVIEW_REASON_INSUFFICIENT`) instead of short-circuiting on the first failure or collapsing checkpoint blockers to generic `READINESS_BLOCKED`.
