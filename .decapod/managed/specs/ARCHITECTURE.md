## Dual-Root Pass 1 Accepted-Base Parity Diagnostics (#2915)

- **Fail-closed parity attribution (`#2915`, `src/decapod/core/native_proof/snapshot.rs`, `src/decapod/core/validation_runtime.rs`)**:
  - Adds `native_proof::snapshot::accepted_base_divergent_paths` to compute exact relative paths where the frozen Pass 1 overlaid snapshot differs from the pure `accepted_base_sha` tree.
  - Adds `validation_runtime::{AcceptedBaseParity, DualRootPass1Failure, classify_dual_root_pass1_failure, format_dual_root_pass1_failure, diagnose_accepted_base_parity}` wired into `execute_dual_root_base_verifiers` and readiness blocker-code extraction.
  - When Dual-Root Pass 1 fails on an overlaid verifier, Decapod runs a bounded parity diagnostic on the unmodified `accepted_base_sha` checkout (`diagnose_accepted_base_parity`). If the exact same verifier fails on `accepted_base_sha` (`AcceptedBaseParity::BrokenOnAcceptedBase`), readiness remains **strictly blocked** (`publication_ready = false`, fail-closed) while emitting the distinct `BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE` blocker code and actionable guidance (`fix accepted_base_sha first` or obtain an owner-authorized contract transition) instead of misattributing a broken base to a candidate regression. If the base passes (`AcceptedBaseParity::BasePassed`) or parity cannot be proven (`AcceptedBaseParity::Inconclusive`), the failure remains `ACCEPTED_BASE_VERIFIER_FAILED`.

## Plane 4 Sidecar Witness Repair & Actionable Corruption Diagnostics (#2904)

- **Atomic sidecar Plane 4 quarantine-and-reinitialize (`#2904`, `src/decapod/core/witness_store.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  - Adds `witness_store::repair_witness_db(witness_db_path, dry_run) -> Result<WitnessRepairReport, DecapodError>` and `StateCommand::RepairWitnesses` (`decapod state repair-witnesses [--dir <DIR>] [--dry-run] [--format text|json]`).
  - Resolves the active sibling sidecar target via `resolve_project_state_target` and fails closed (`STATE_SIDECAR_NOT_INITIALIZED`) if `<parent>/<repo>.decapod` is not initialized, isolating repair strictly to `<repo>.decapod/.local/witnesses.db` without touching Plane 2/3 Git-native sidecar objects/refs or legacy `.decapod/data/`.
  - On healthy or absent stores, runs read-only `inspect_witness_db` with zero disk mutations (`status: "healthy"` or `"absent"`). On corruption with `--dry-run`, reports `status: "corrupt_dry_run"` with exact path, byte size, SHA-256 digest, and planned timestamped sibling quarantine path (`.local/witnesses.db.corrupt.<utc-ts>`) without modifying disk. On apply, acquires the exclusive advisory witness flock, re-checks integrity, atomically renames the corrupt `witnesses.db` (plus any `-wal`/`-shm`/`-journal` sidecars) to `.local/witnesses.db.corrupt.<utc-ts>` preserving forensic bytes, reinitializes a clean rollback-journal (`DELETE`, `synchronous=FULL`) Plane 4 schema via `initialize_witness_db_locked`, and verifies post-repair health (`status: "repaired"`).
- **Actionable `Corrupt` open error hints (`#2904`, `src/decapod/core/witness_store.rs`)**:
  - `HostWitnessStore::map_witness_storage_error` enriches `AdapterErrorKind::Corrupt` failures during `connect_write`, `connect_read`, and `ensure_initialized` while preserving `DecapodError::StorageError` and `StorageFailureKind::Corrupt`, appending an actionable recovery hint pointing to `decapod state repair-witnesses --dry-run` and `decapod state repair-witnesses`.

## Release Projection Fast Refresh (#2945), Remote-Only Disk Reserve Scoping (#2946) & Review/Checkpoint CLI Guidance (#2947)

- **Atomic existing-Dockerfile release pin refresh in `specs.refresh` (`#2945`, `src/decapod/core/project_specs.rs`, `src/decapod/lib.rs`)**:
  - Adds `project_specs::refresh_specs_and_existing_managed_dockerfile` called by `handle_specs_refresh` so `decapod rpc --op specs.refresh` updates both `.decapod/managed/.manifest.json` and an existing `.decapod/managed/Dockerfile.decapod` via `plugins::container::refresh_managed_dockerfile_release` in a single fast call without spuriously creating a Dockerfile where none exists.
  - Updates `check_review_projections`'s `RELEASE_PROJECTION_DRIFT` remediation guidance to point directly to `decapod rpc --op specs.refresh` (alongside `decapod govern project-check --refresh-specs`).
- **Committed-base remote-only validation disk reserve (`#2946`, `src/decapod/core/proof.rs`, `src/decapod/core/workspace_capacity.rs`)**:
  - Adds `ProjectProofConfig::uses_remote_only_validation`, `load_committed_project_config`, and `default_remote_validate_reserve` (`(total_bytes / 100).clamp(512 MiB, 4 GiB)`).
  - `require_validate_disk_headroom` reads `[workspace]` and `[proof]` strictly from `base_commit` so candidate edits cannot weaken host policy: explicit committed `min_free_bytes` always wins, local-proof repos and worktree creation preserve the 32 GiB `default_host_reserve`, and only committed remote-only source-CI repos (remote preflight enabled, empty `commands`, `repository_contract: None`, `rust_workers: None`) with omitted `min_free_bytes` use the bounded 4 GiB remote-preflight default reserve.
- **Canonical `review-spec` path help & `PUBLICATION_MATERIAL_BINDING_REQUIRED` rev-parse hint (`#2947`, `src/decapod/cli.rs`, `src/decapod/plan_governance.rs`, `src/decapod/core/workspace.rs`)**:
  - Documents the 4 canonical living-spec paths (`ARCHITECTURE.md`, `INTERFACES.md`, `OPERATIONS.md`, `SECURITY.md`) on `PlanCommand::ReviewSpec.path` and in `plan_governance::review_spec`'s validation error, and appends a copy-pasteable `$(git rev-parse ...)` remediation hint to `verify_provider_publication_material`'s `PUBLICATION_MATERIAL_BINDING_REQUIRED` error.

## Remote Tag Drift Classification (#2582), Audited Workstream Consolidation (#2830) & Local Compute Slot Release (#2948)

- **Fail-closed remote tag drift classification & text blocker deduplication (`#2582`, `src/decapod/core/snapshot_provider/snapshot.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/lib.rs`)**:
  - `snapshot::describe_remote_tag_drift(local, remote)` partitions divergences into `remote_only`, `local_only`, and `mismatched` tag sets (bounded to 5 sampled ref names per category). `verify_remote_tags` rejects every non-empty drift with `io::ErrorKind::InvalidData`, returning `REMOTE_TAGS_UNFETCHED` + `git fetch origin --tags` strictly when `local_only` and `mismatched` are both empty.
  - `validation_runtime::format_blockers_text(blockers)` groups identical `(code, detail)` tuples in first-seen order for CLI text rendering in `lib.rs::run_validate_command_remote`, summarizing repeated entries as `<code> (x<N> checks; e.g. <sample>): <detail>` while leaving JSON readiness output unaltered.
- **Typed multi-workstream consolidation audit trail (`#2830`, `src/decapod/core/governance_document.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  - Adds `WorkstreamConsolidation` (`#[serde(deny_unknown_fields)]`) and optional `GovernanceDocument.consolidations` (`#[serde(default, skip_serializing_if = "Vec::is_empty")]`), validated in `validate_document` and preserved across `reconcile_same_workstream`.
  - Extends `ReconcileMergeOptions` with `consolidate_workstreams: Option<ConsolidateWorkstreamsRequest>` and routes explicitly authorized distinct-workstream merges through `reconcile_workstream_consolidation`, which enforces non-empty reason, exact `HEAD`/`MERGE_HEAD` `change.id` match, matching `target_base`, and `inspect_checkpoint_history(...).history_proven == true` on both parents before preserving `ours.change` and `ours.checkpoints`, 3-way-merging `baseline.policy`, `resolutions`, and `claims`, clearing `sections["validation"]`, appending the `WorkstreamConsolidation` record, and executing `#2909`'s working-tree spec heading audit.
- **Phase-scoped host validation slot ownership (`#2948`, `src/decapod/core/validate_slot.rs`, `src/decapod/lib.rs`, `src/decapod/validation_scope.rs`)**:
  - `run_validate_command` transfers ownership of `Option<ValidateSlotGuard>` through `scope.dispatch` so `run_validate_command_local` retains the `flock` guard for the entire local proof run while `run_validate_command_remote` retains it across `verify_fast_structural_readiness_prerequisites` (including local `cargo fmt` preflight) and invokes `validate_slot::release_before_remote_wait` (and explicitly drops on fast-fail prior to `std::process::exit(1)`) strictly before calling `run_current_workbranch_readiness_with`.

## Inline Remote-CI Poll-Loop Heartbeat (#2907), Merge Spec Heading Audit (#2909) & Normalization Polish (#2898)

- **Synchronous inline poll-loop lease heartbeat (`#2907`, `src/decapod/core/snapshot_provider/automatic.rs`, `src/decapod/core/validation_runtime/snapshot.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/todo_state.rs`, `src/decapod/core/validation_history.rs`, `src/decapod/lib.rs`)**:
  - Introduces `automatic::PollLeaseHeartbeat<'a>` (`DEFAULT_INTERVAL = 300s`) and `wait_for_source_runs_with_retry_policy_and_heartbeat`, invoked synchronously on the caller's thread after each non-terminal `poll_inner` cycle (strictly `INV-DAEMONLESS`, zero background threads or daemons, zero mutation if remote CI is already terminal on poll 1).
  - Wires `SnapshotHost::with_poll_lease_heartbeat` in `lib.rs` using `ValidationBinding::task_custody()` (`(task_id, assignee, lease_generation)`) into `todo::heartbeat_validation_lease_for_actor`, which dispatches to SQLite `heartbeat_claim_lease_for_authenticated_actor_at` (generation-fenced `todo.heartbeat` preserving `lease_generation` and `revision`) or sidecar `todo_state::heartbeat_validation_lease_state_at` (syncing control refs and executing atomic same-holder, same-generation `FrontierTodoStore::heartbeat_lease` CAS).
  - Any foreign takeover, explicit release, generation bump, provisional offline authority, or expiry maps fail-closed to `TASK_LIFECYCLE_CUSTODY_CHANGED`, aborting polling immediately and surfacing `Blocker { code: "TASK_LIFECYCLE_CUSTODY_CHANGED", .. }` in `SnapshotHost::select`.
- **Deterministic Living Specs `

## ` heading regression audit (`#2909`, `src/decapod/core/project_specs.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`, `src/decapod/core/governance_document.rs`)**:
  - `project_specs::extract_top_level_spec_headings` parses top-level ATX `

## ` headings while tracking CommonMark 

```` ``` ```` / `~~~` fenced code blocks so code examples never trigger false positives.
  - `audit_spec_heading_regressions_against_working_tree` and `audit_spec_heading_regressions_between_commits` enumerate `.decapod/managed/specs/*.md` at the resolved accepted base commit and detect dropped headings (including deleted spec files), emitting `SpecHeadingAuditReport` (`SPEC_HEADING_REGRESSION`).
  - `merge_reconcile::reconcile_merge_with_options` resolves the accepted base commit (preferring `MERGE_HEAD` when accepted on `target_base`, then `origin/<target_base>` / `refs/heads/<target_base>` / `change.base_commit` / `merge-base`), runs the working-tree audit before saving `.decapod/governance.json`, fails closed by default on dropped headings, and permits intentional removal only when `ReconcileMergeOptions { allow_dropped_spec_headings: true }` is explicitly supplied.
- **Ring-0 pattern & exemption path normalization (`#2898`, `src/decapod/core/trajectory/execution.rs`, `src/decapod/core/validation_history.rs`)**:
  - `normalize_governed_pattern` rejects `?`, `[`, and `]` for symmetry with `normalize_governed_path` while retaining `*` / `**` / root `"."` glob support.
  - `normalize_exemption_rel_path` strips leading `./` segments consistently across `ReleaseTransitionClaim.changed_paths` and `ReleaseExemptionPolicy.allowed_exemption_paths` before exact set comparison against `git diff --name-only base..sha`, while still rejecting bare `./`, NUL bytes, and parent traversal.

## Container/VirtioFS-Aware Checkout Observation Timeout Architecture (#2908)

- **Bounded timeout resolution & typed timeout propagation (`src/decapod/core/workspace.rs`)**:
  - `resolve_observe_checkout_timeout_from_raw(raw, container_or_load)` resolves `15s` on native hosts and `45s` when `observe_checkout_container_or_load()` detects a container (`DECAPOD_CONTAINER`, `/.dockerenv`, `/run/.containerenv`, `container` env) or elevated host load (`local_preflight::host_under_ambient_load()`), clamping `DECAPOD_OBSERVE_CHECKOUT_TIMEOUT_SECS` strictly to `[15, 180]s` and falling back to the bounded default on `0`/invalid input.
  - `listed_worktrees_with_git` and `git_capture_checkout_probe` execute bounded captures (`ProcessLimits` capped at `180s`, `8 MiB` max output) and classify `Termination::TimedOut` explicitly as `CheckoutObservationTimeout` (`is_worktree_list = true` for `worktree list --porcelain -z`) rather than silently swallowing timeouts into `registered = false`.
  - `observe_checkout_checked(path) -> Result<CheckoutIdentity, CheckoutObservationTimeout>` surfaces typed timeouts to authoring custody while preserving `pub fn observe_checkout(path) -> CheckoutIdentity` (which fails closed to `CheckoutIdentity::unknown()` on timeout for backwards-compatible callers) and surfacing `decapod workspace prune-merged` in `get_workspace_status_for_actor`'s `resolve_hint`.
- **Fail-closed authoring custody & TOCTOU recheck separation (`src/decapod/core/authoring.rs`)**:
  - Routes all initial checkout verification and pre-commit TOCTOU re-observation call sites (`attach_external_authoring`, `detach_external_authoring`, `check_authoring`, `state_attach_external_authoring`, `state_detach_external_authoring`, `state_check_authoring`) through `workspace::observe_checkout_checked(checkout)`.
  - Distinguishes transient VirtioFS `worktree list` timeouts (`AUTHORING_CHECKOUT_UNVERIFIED: TIMEOUT_UNDER_LOAD` + `decapod workspace prune-merged`) from genuine checkout mutation (`reobserved != observed` -> `AUTHORING_CHECKOUT_CHANGED`) and genuine unregistered/protected/main checkouts (`AUTHORING_CHECKOUT_UNVERIFIED` without `TIMEOUT_UNDER_LOAD`).

## Release workflow activation (#2642, #2849, #2879)

The CI controller retains its Docker timeout contract. The release controller admits the earlier CLI parity workflow and its reviewed draft successor. The live workflow matches the successor byte for byte. Its host job changes publication order while preserving the earlier owner, plan, local and global builds and announcement jobs. Release-plz creates a draft without requesting latest status. Only the host publishes the assembled release.

## Plane 4 Rollback-Journal Witness Storage (#2885) & Published `0.206.x` Entrypoint History Architecture (#2883)

- **Rollback-journal Plane 4 `HostWitnessStore` with advisory `flock` & WAL transition (`#2885`, `src/decapod/core/witness_store.rs`, `src/decapod/core/state_runtime.rs`)**:
  - Replaces `PRAGMA journal_mode = WAL` with `PRAGMA busy_timeout = 10000; PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;` wrapped by `LockedWitnessConnection` (`conn` dropped strictly before `_lock: WitnessFileLock` on `witnesses.db.lock` via `fs2::FileExt` bounded 10s timeout), eliminating `-shm` shared-memory mmap across host macOS <-> Linux VM `virtiofs` bind mounts.
  - Detects pre-existing WAL-mode witness stores (`is_wal_header_or_sidecars_present` inspecting SQLite header bytes `18..20` and `-wal`/`-shm` sidecars) under exclusive `flock`, runs `PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode = DELETE;`, verifies `journal_mode == "delete"`, closes the transition connection, and removes residual `-wal`/`-shm` sidecars cleanly.
  - `inspect_witness_db` executes strictly non-mutating raw-byte verification (zeroed page 0 `WITNESS_DB_PAGE0_ZEROED`, truncated header, SQLite magic header) plus read-only SQLite `SELECT quick_check FROM pragma_quick_check` and `SELECT journal_mode FROM pragma_journal_mode` without creating lockfiles or altering corrupt bytes.
  - `recover_witness_db` acquires the exclusive witness lock, refuses to overwrite healthy stores unless `force_if_healthy` is set (`WITNESS_DB_ALREADY_HEALTHY`), archives original corrupt bytes and any `-wal`/`-shm`/`-journal` sidecars with byte-for-byte SHA-256 verification alongside `quarantine-receipt.json` (`decapod.witness-quarantine-receipt.v1`), deletes corrupt live files, reinitializes a clean `DELETE`-mode store, and verifies post-recovery health.
- **Fail-closed Plane 4 diagnostics & pre-startup sidecar recovery routing (`#2885`, `src/decapod/plugins/doctor.rs`, `src/decapod/core/storage_inventory.rs`, `src/decapod/lib.rs`)**:
  - `doctor::check_databases`, `storage_inventory::inspect`, `StateCommand::Status`, `StateCommand::Witness`, and pre-startup `run_sidecar_witness_database_cli` (`DatabaseCommand::{Verify,Recover}` for sidecar repos lacking `decapod.db`) route through `witness_store::{inspect_witness_db, recover_witness_db}` before startup migrations so operators can diagnose and recover corrupt Plane 4 stores even when normal worktree/action commands fail closed.
- **Dedicated historical entrypoint template module preserving `assets.rs` `syn` extraction (`#2883`, `src/decapod/core/historical_entrypoints.rs`, `src/decapod/core/assets.rs`, `src/decapod/core/entrypoint_integrity.rs`, `src/decapod/core/entrypoint_integrity/history.rs`, `src/decapod/core/integration_removal.rs`)**:
  - Houses the verbatim published `v0.200.0..=v0.206.2` canonical templates in `core::historical_entrypoints` so `entrypoint_integrity::history`'s bounded `syn` extractor over `src/decapod/core/assets.rs` stays compact and unambiguous.
  - `assets::recognized_prior_templates(surface)` aggregates exact published prior templates consumed uniformly by `refresh_entrypoint_metadata`, `classify_entrypoint_alignment`, `accepted_base_template_transition`, consumer-branch historical verification (`commit != head` with `split_managed_and_user_authored`, valid semver release, and exact `fingerprint_for_payload`), and `integration_removal::is_valid_rendered_entrypoint`.

- Core modules (250): `action_admission`, `admission_receipt`, `agent_eval`, `agent_interop`, `analyze`, `anneal_pilot`, `ansi`, `artifact_clarity`, `assets`, `assurance`, `atomic`, `auth`, `authoring`, `backend`, `bounded_process`, `branch_readiness_proof`, (+234 more)

## Formal Factory Kernel Architecture (#2661, #2589, #2588, #2578, #2868)

- **Schema-versioned intent alignment assessment & historical custody (`#2661`, `src/decapod/core/trajectory.rs`, `src/decapod/core/governance_document.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`)**:
  - Advances `TRAJECTORY_SCHEMA_VERSION` to `"1.2.0"` while keeping `is_supported_trajectory_schema` compatible with `"1.0.0"` and `"1.1.0"` so unmodified legacy artifacts verify their recorded hashes verbatim without mutating historical verdicts, whereas `write_trajectory`, `append_instruction`, and `merge_trajectory_section` (when `derived_intent`, `original_intent`, or `intent_alignment_assessment` changes during 3-way merge) upgrade legacy `1.0.0`/`1.1.0` trajectories to `"1.2.0"`.
  - Adds optional `intent_alignment_assessment: Option<IntentAlignmentAssessment>` to `TrajectoryArtifact` and `TrajectoryUpdate` (merged deterministically in `merge_reconcile.rs`) and computes `verdicts.intent_alignment: TrajectoryVerdict` via `compute_intent_alignment_verdict`: returns `TrajectoryVerdict::Unassessed` when absent, empty, stale (`accepted_source_revision` / `interpretation_digest`), or lacking non-empty `required_obligations`; returns `TrajectoryVerdict::Unsupported` on qualified independent (`criterion_evidence_qualifies`) `IntentCriterionOutcome::Contradicted`; rejects `AlignmentEvidenceKind::MakerSelfTest` and `AlignmentEvidenceKind::TextSimilarityOrSummary`; and returns `TrajectoryVerdict::Supported` strictly when every required obligation is satisfied by independent revision-bound evidence.
- **Presentation-invariant obligation fingerprinting & governed transition recovery (`#2589`, `src/decapod/core/obligation_ledger.rs`, `src/decapod/core/governed_transition.rs`, `src/decapod/core/sidecar_state.rs`)**:
  - `derive_obligation_ledger` computes `state_fingerprint` over material obligation fields without presentation-only `next_admissible_action`, and `StagnationTracker::governed_fingerprint` hashes `task_id`, `head_commit`, `ledger_fingerprint`, `satisfied`, `unresolved_ids` (`unresolved_obligations.keys()` only, excluding display recovery hint strings), and `evidence_digests`.
  - `transition_trace` assigns a unique ULID `attempt_id` per call; `transition_event_id` derives `govern-{prior_state}-attempt-{attempt_id}` when `attempt_id` is non-empty (or `govern-{prior_state}-{digest[..24]}`); and `record_transition` uses fresh occurrence event IDs (`govern-...-occ-{ulid}`) whenever `attempt_id` is `None`/blank so unkeyed stops never silently collapse while keyed redeliveries remain idempotent across wall-clock `ts`. Sidecar trace storage (`SidecarStateRepo::{append_transition_trace_event, list_transition_trace_events_local, list_transition_trace_events}` on `refs/decapod/governance/traces`) persists monotonic `metadata["seq"]` so sidecar and SQLite readback orders match identically within the same second and redelivery returns strictly idempotent `seq`. `record_transition_durable` returns the exact `event_id` persisted by `record_transition` and surfaces `TransitionRecordOutcome::ReconciliationPending` on persistence failure.
  - `decide_governed_transition` encodes the 5-check decision table (`NeedsCheck`, `ScopeCheck`, `GrantCheck`, `RecordCheck`, `EvalVerdict` -> `TransitionAction`), requiring non-empty canonical identity, `event_id`, and `destination` before advancing. `PendingAttempt` enforces valid identity, finite-deadline expiry/race arbitration via an independent clock, digest validation (`sha256:`-prefixed or hex) before comparing against already-`Completed` attempts so malformed noise leaves `Completed` intact (`can_retry() == false`) and malformed pre-deadline inputs never falsely expire deadlines, conflicting valid completion-hash rejection with `remaining_attempts = 0` (`can_retry() == false` even after readback), and readback-evidence-gated retry (`record_readback_confirmed(&mut self, readback_evidence_hash: &str) -> bool`).
- **Effect-boundary scope freeze after execution resume (`#2588`, `src/decapod/core/trajectory/execution.rs`)**:
  - `evaluate_effect_boundary(root, run_id, checkpoint_id, request)` re-runs `verify_execution_resume(root, run_id, checkpoint_id)`, retains and cross-checks the verified `ExecutionCheckpoint` (`task_id`, claimed task custody for `request.actor`, `run_id`, `policy_digest`, bound trajectory `repo_scope` / `active_boundaries`, and plan `todo_ids` / `forbidden_paths`), normalizes concrete `target_paths` (`normalize_governed_path` rejecting `..`, leading `/`, NUL, backslashes, glob metacharacters `*`/`?`/`[`/`]`, and empty sets) and governed `*`/`**`/root `"."` patterns (`normalize_governed_pattern` collapsing consecutive `**` with `O(n * m)` DP `match_glob_segments`) consistently across `AcceptedConstraint`, `LiveDelegationGrant`, `adopt_scope_edit`, `plan.constraints.forbidden_paths`, and `trajectory.repo_scope`, crosses `AcceptedWorkScope` against `LiveDelegationGrant` (requiring non-empty `grant_id`, matching `required_holder`, non-self-minting `holder != actor`, and matching non-empty `policy_revision`), enforces fail-closed `ProofJudgment::Failed`, and checks `EffectRecordState::{Recorded, PreDispatchAppendFailed, PostDispatchAckLostAwaitingReadback, StaleRecord}` to return `EffectBoundaryAction::{Allow, RouteMissingPermissionToHolder, WithholdOutOfScopeWork, WithholdBothScopeAndPermission, WithholdReconciliationPending, RequireReadbackBeforeRetry, WithholdMissingOrStaleDependency}`. `adopt_scope_edit` validates non-empty owner/actor/proposal/distinct revisions, rejects empty `constraints`, blank `added_actions`, and empty no-op edits, and normalizes `added_paths` and `removed_forbidden_paths` via `normalize_governed_pattern`.
- **Claim-level independence qualification & selective re-evaluation (`#2578`, `src/decapod/core/governed_transition.rs`)**:
  - `judge_verifier_integrity` canonicalizes `evidence_ref` (trim, strip optional case-insensitive `sha256:`, lowercase) before checking distinctness across required `IsolationAxis` entries.
  - `qualify_claim_independence` checks state completeness (`Unknown`) and policy/verdict state freshness (`Stale`) before recorded-verdict failure checks (preserving current-state `RecordedIndependentVerdict::Failed` even when `policy.require_independent_verification == false` without letting stale `s0` failures override repaired `s1` states), evaluates the deduplicated union of `policy.required_isolation_axes` and `caller_required_axes`, fails closed on blank `envelope.verifier_identity`, validates non-empty trimmed policy/attribution/actor fields across all six roles (`implementation`, `assertions`, `expected_data`, `helper`, `evaluation_instructions`, `selection_process`), rejects maker/reviewer/evaluator/delegating-`human_principal` identity conflicts (including self-delegated evaluator and reviewer-as-principal), enforces `requires_routine_human_approval` honestly in `routine_human_wait_required`, and requires a recorded blinded `ProofJudgment::Proven` `RecordedIndependentVerdict` when `policy.require_independent_verification == true` while preserving `ordinary_evidence_judgment` separately.
- **Sidecar target/workunit verification lookups & Git-verified release exemptions (`#2868`, `src/decapod/core/validation_history.rs`)**:
  - Routes `lookup_for_target`, `lookup_current_workunit`, and explicit-reference `current_workunit_proof` (`lookup_current_workunit_record`) onto `refs/decapod/governance/verification` when `history_uses_sidecar()` is active, keeping preserved historical `lookup` / `lookup_record` readable while prioritizing `VALIDATION_HISTORY_REVOKED` over `VALIDATION_HISTORY_SUPERSEDED` (and both over `TARGET_SCOPED_PROOF_REJECTED`) across all disposition events and enforcing `requirement_binding`.
  - `evaluate_target_verification_status` validates `sha` via `require_sha` first, maps backend-unsupported, sidecar-unavailable, invalid SHA, and corrupt/tampered sidecar digest errors fail-closed to `TargetVerificationStatus::Unavailable`, and authorizes `TargetVerificationStatus::AuthorizedExemption` ONLY when `TARGET_SCOPED_PROOF_MISSING` holds, policy/actor fields are non-empty and match, `base_sha` is a verified strict Git ancestor of `sha`, and actual `git diff --name-only base_sha..sha` changed paths are non-empty, equal the normalized `claim.changed_paths` set, and lie strictly inside `policy.allowed_exemption_paths`.
- **Implementation vs. follow-up wiring**: Core schema, ledger, transition-trace, verifier-integrity, and sidecar validation-history paths are wired directly in existing kernel modules; `evaluate_effect_boundary`, `decide_governed_transition`, `PendingAttempt`, `qualify_claim_independence`, and `evaluate_target_verification_status` are implemented and tested as standalone Ring-0 primitives pending follow-up CLI/harness orchestration wiring.

## Agent-Initiated Authenticated Checkout & Durable Recovery Architecture

- **Single shared HTTPS continuation URL validator (`src/decapod/core/cloud_admin.rs::validate_checkout_continuation_url`)**:
  - Builds directly on `validate_https_portal_url` (strict `https://`, valid authority, zero userinfo/fragments/whitespace/credential query parameters) and additionally rejects loopback/unspecified hosts, reserved documentation/placeholder domains (`example.com`, `*.invalid`, `*.test`, `localhost`), and placeholder path/template markers while accepting verified HTTPS provider URLs (including Stripe `/g/pay/...`, `/c/pay/...`, `pay.stripe.com/...`, and authenticated site continuation URLs) without hardcoding a single prefix.
  - Applied to both `cloud_admin::enroll_repository` (`checkout_url`) and `MarketplaceClient::initiate_checkout` (`continuation_url`).
- **Extended `MarketplaceClient` buyer-approved purchase & status pipeline (`src/decapod/core/marketplace.rs`)**:
  - Reuses the existing authenticated `MarketplaceClient` session (`LocalMarketplaceSession`), outside-repo store (`DECAPOD_MARKETPLACE_HOME`), and bounded HTTP transport (`http_request_bounded`) against unified endpoints: `POST /v1/marketplace/checkout/offers`, `POST /v1/marketplace/checkout/operations`, and `GET /v1/marketplace/checkout/operations/{operation_ref}`.
  - `CheckoutOffer::compute_digest` binds principal, item kind/id, scope, seat quantity, currency, amount, recurrence, discounts, tax disclosure, quote approval state, and engagement/invoice identity into a deterministic SHA-256 digest so sign-in account changes or price/terms drift fail closed with `CHECKOUT_REQUOTE_REQUIRED:{account_changed,price_or_terms_changed}`.
  - `MarketplaceClient::initiate_checkout` returns `NotInitiated` with zero network calls on `Declined`/`Silence`, returns `QualificationRequired` with zero network calls for unapproved service quotes, rejects device-token quote issuers (`CHECKOUT_DEVICE_TOKEN_CANNOT_APPROVE_QUOTE`), enforces bounded short-lived handoff TTL (`<= MAX_HEADLESS_HANDOFF_TTL_SECS`), deduplicates retries/duplicate prompts via deterministic `compute_checkout_idempotency_key` + `resume_operation_ref`, persists only `LocalCheckoutOperationRecord` (opaque `operation_ref`, zero URLs/tokens/card data) under `<store_root>/checkout-operations/`, and emits a redacted `CheckoutHandoffTelemetrySummary` (`continuation_url_redacted: true`).
  - `MarketplaceClient::verify_checkout_operation` resumes in a fresh process from `operation_ref`, rejects browser-redirect-only status (`provider_verified == false || verification_source == "browser_redirect"`), and verifies item-specific provider-backed evidence (`ProAllocationEvidence`, `PaidPluginEntitlementEvidence` with strict `project_activated == false`, or `ServicePaymentEvidence` matching exact `engagement_id` and `invoice_id`).

## Omnigent evidence boundary (#2862)

The Decapod report and its adjacent JSON inventory bind each measured run to
the SHA-256 of the original session file. DL-RES-002 records the local report
and inventory digests. The research repository owns versioned public bytes,
their checksums and the mapping to the original archive. The offline verifier
checks local relationships without making a network request. A remote
download and replay establish availability separately.

## Scoped Containment & Lost-Reply Reconciliation Architecture (#2880)

- **Scoped containment & evidence-bound recovery kernel (`#2880`, `src/decapod/core/action_admission/scoped_containment.rs`, re-exported from `src/decapod/core/action_admission.rs`)**:
  - Reuses `BoundaryPolicy`, `ActionAdmissionRequest`, `ActionAdmissionDecision`, `ActionEffectReceipt`, `EnforcementMode`, `HostEnforcementProfile`, `ObservedEffectStatus`, and `ReconciliationStatus` with zero duplicate scheduler, ledger, or daemon.
  - `apply_scoped_disposition` and `resolve_effective_disposition` enforce verified authority, restriction non-enlargement (`validate_restriction_non_enlargement`), terminal retirement immutability, order-independent resolution across duplicate deliveries and conflicting same-epoch revisions (failing closed toward the most restrictive disposition), and immunity to non-authorizing lifecycle events (`WorkerProcessExit`, `ServiceRestart`, `TransportReconnect`, `LeaseExpiryOrRotation`, `AgentHandoff`).
  - `build_containment_readback` separates authority disposition, observed worker lifecycle, transport delivery, admitted effect state, and `EvidenceQualificationStatus` (`requested`, `acknowledged`, `independently_confirmed`, `pending_unknown`, `unsupported`), retaining `last_confirmed_observation` with explicit scope and freshness while refusing to claim universal OS termination (`claims_universal_os_termination = false`).
  - `apply_delayed_acknowledgment` and `reconcile_lost_reply_before_replacement` reconcile interruptions across `BeforeDispatch`, `AfterAdmission`, `AfterTargetAcceptanceBeforeReply`, and `AfterIndependentReadback`: stale acknowledgments cannot downgrade acted/verified operations or renew custody; single fresh matching effects return `ReconciledWithoutReplay`; confirmed absence over a complete independent observation returns `EligibleForFreshRetry` only when the current boundary permits; incomplete/stale observations stay `UnresolvedPendingReconciliation`; duplicate/conflicting effects return `ScopedInvestigationRequired` even when final bytes match.
  - `correlate_helper_revision_fanout` preserves every task's `first_proposal_digest`, counts `stopped`, `escaped`, `repaired`, `repeated`, and `uncertain` effects separately, and scopes intervention exclusively to proven dependencies (`#2737`). `recover_for_cold_recipient` recovers candidate, accepted intent, remaining obligations, current scope, and eligible evidence with zero chat history while keeping historical evidence inspectable with `is_current_proof = false`.

  3. `evaluate_composed_integration`: verifies peer contributions against exact `(base_sha, composed_head_sha, composed_tree_sha)` bindings, accepted behavioral criteria, and intent-bound `required_results` (`#2895`) without hidden oracles, schedulers, agent-count/model assumptions, or manager roles, failing closed on `GreenLocalBrokenIntegration`, `LocalChecksInsufficientAlone`, `StaleComposedCheckBinding`, `OmittedAcceptedBehavior`, `MissingRequiredResult`, `SupersededRequiredResult`, `StaleRequiredResultCandidate`, `ConflictingRequiredResults`, and `UnauthorizedIntentAmendment`, while emitting canonical order-invariant `RequiredResultsDiagnostics` distinguishing missing required inputs, optional results, authorized replacements, and explicit principal-authorized `IntentResultAmendment` changes.

## Sidecar Verification Lookup Parity (#2868) & Embedded `decapod memoria` Sidecar Routing (#2843)

- **Plane 2 sidecar verification query parity (`#2868`, `src/decapod/core/validation_history.rs`)**:
  - `validation_history::lookup_for_target` and `validation_history::lookup_current_workunit` now read `refs/decapod/governance/verification` via `SidecarStateRepo::list_validation_history_events` when `history_uses_sidecar(store, root)?` is true.
  - Because `SidecarStateRepo::list_control_records_at_oid` sorts events deterministically by `(recorded_at_secs, event_id)`, out-of-order older deliveries cannot shadow newer eligible receipts across restarts or cold clones.
  - Current-credit scoped/workunit lookups (`lookup_for_target`, `lookup_current_workunit`, and `current_workunit_proof` with an explicit reference) filter out revoked/superseded records through `check_sidecar_disposition`, returning explicit `TARGET_SCOPED_PROOF_REVOKED` / `TARGET_SCOPED_PROOF_SUPERSEDED` / `WORKUNIT_PROOF_REVOKED` / `WORKUNIT_PROOF_SUPERSEDED` errors when no eligible observation remains, while `lookup` and `lookup_record` retain access to historical evidence (with completion applicability still gated by `check_sidecar_proof_applicable_for_completion`).
  - `lookup_current_workunit` validates matching custody via `todo::check_validation_binding_state` without touching SQLite; hosted cloud backends continue to fail closed at `require_local` (`VALIDATION_HISTORY_BACKEND_UNSUPPORTED`).
- **Branchless sidecar routing for `decapod memoria` (`#2843`, `src/decapod/core/memoria_cli.rs`, `src/decapod/core/sidecar_state.rs`)**:
  - Extracts `SidecarStateRepo::list_advisory_entries_local(&self)` so read-only CLI surfaces can issue `fetch_writer_refs()` explicitly, capture transport failures without swallowing them, and read local `refs/decapod/writers/*` state without mutating refs or creating a `main` branch.
  - `memoria_cli::resolve_sidecar_project_root` routes `init`, `status`, `remember`, `recall`, and `search` (when `--store` / `MEMORIA_STORE` is absent) onto the `<parent>/<repo>.decapod` sidecar whenever `state_runtime::effective_state_backend_for_project` resolves `StateBackendKind::Sidecar`, leaving bare Git repositories and legacy SQLite projects on `RepoMemoriaStore` and explicit `--store` paths on `MemoriaEngine`.
  - Read-only `status`/`recall`/`search` never lazily initialize a missing sidecar or create `.decapod/data/decapod.db`, never consult ambient `~/.memoria` or separate personal `--store` repositories, exclude `revoked`/`superseded`/`pending`/`proposed`/`draft` entries from accepted answers, and classify `knowledge_state` (`missing_sidecar`, `empty`, `pending`, `inaccessible`, `stale`, `populated`) and `sync_state` (`missing_sidecar`, `local_only`, `synced`, `inaccessible`) distinctly.

## Load-Aware Slot-Serialized Preflight, Bounded VirtioFS Git Timeouts & Read-Only Strictly-Behind Canonical Local Target Architecture (#2901, #2682, #2642, #2882, #2871)

- **Slot-serialized, clean-commit-deduplicated local `rustfmt` preflight (`#2901`, `src/decapod/core/validate_slot.rs`, `src/decapod/core/validation_runtime/local_preflight.rs`, `src/decapod/lib.rs`)**:
  - `validate_slot` tracks process-held `ValidateSlotGuard` instances via `ACTIVE_PROCESS_SLOT_GUARDS` (`current_process_holds_slot()`) and exposes `active_other_slot_count(slot_dir)`. `local_preflight::acquire_preflight_slot_if_configured` acquires a blocking validation slot when `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS` is set and the current process does not already hold an outer slot guard from `run_validate_command`, serializing `cargo fmt --all -- --check` across concurrent local validations without self-deadlock.
  - `local_preflight::verify_rustfmt_with_cargo_dedup` keys a process-local `VERIFIED_CLEAN_FMT_COMMITS` cache on `(canonical_repo_root, HEAD^{commit}, HEAD^{tree})` verified clean via `git status --porcelain=1` so `verify_remote_cli_fast_preflight` and `SnapshotHost::stage()` never execute `cargo fmt --all -- --check` twice on the same unchanged clean commit while immediately re-running on any dirty file or new commit.
  - `resolve_local_fmt_timeout_from_raw` selects `120s` default (`240s` when `host_under_ambient_load()` detects active peer slots or Unix 1m `getloadavg >= cpus`), parses `DECAPOD_LOCAL_PREFLIGHT_FMT_TIMEOUT_SECS` clamped to `[5, 300]s` (treating `0`/invalid as bounded default), and surfaces `Termination::TimedOut` as distinct fail-closed `LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD` (`TIMEOUT_UNDER_LOAD`) in both `local_preflight` and `lib.rs::emit_fast_fail_structural_gate`.
- **Container/VirtioFS-aware bounded `git cat-file` timeout policy (`#2901`, `src/decapod/core/entrypoint_integrity/history.rs`, `src/decapod/core/entrypoint_integrity.rs`, `src/decapod/core/validation_runtime.rs`)**:
  - `resolve_git_cat_file_timeout_from_raw` selects `60s` host default or `120s` container/elevated-load default (detecting `/.dockerenv`, `/run/.containerenv`, `container` env, or `host_under_ambient_load()`), clamps `DECAPOD_GIT_CAT_FILE_TIMEOUT_SECS` strictly to `[15, 300]s` (`0`/invalid falls back to bounded default), and scales `validate_committed_history` deadline proportionally within `[120, 600]s`.
  - Both `history::git_bounded_with_program` and `validation_runtime::git_output` emit `format_git_timeout_under_load` (`TIMEOUT_UNDER_LOAD`) on `Termination::TimedOut` while keeping `ENTRYPOINT_COMMIT_DISCIPLINE` strictly fail-closed and distinct from canonical template tampering.
- **Unified read-only `canonical_local_target` resolver (`#2682`, `src/decapod/core/workspace.rs`, `src/decapod/core/validation_runtime/repository_host.rs`, `src/decapod/core/validation_history.rs`)**:
  - `workspace::resolve_canonical_local_target_oid` inspects `refs/heads/<branch>` and optional `refs/remotes/origin/<branch>` strictly read-only (`protocol.allow=never`, `GIT_NO_REPLACE_OBJECTS=1`, `GIT_GRAFT_FILE=/dev/null`, zero ref or checkout mutation): returns `refs/heads/<branch>` when absent or equal, resolves to `refs/remotes/origin/<branch>` when `is_ancestor(local, origin)` (strictly behind), and fails closed with `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT (<local_ahead_of_origin|diverged>)` otherwise.
  - Shared consistently across `workspace::canonical_local_readiness_repository`, `RepositoryHost::query_target`, `validation_history::CurrentEvidenceInputs::verify_current`, and `HistoricalValidationProof::verify_integration` (`todo done --validated --commit`).
- **Observability HTTP parity & embedded recovery docs (`#2642`, `#2882`, `#2871`, `tests/observability_projections.rs`, `docs/agent/error-recovery.md`)**:
  - `issue_874_bounded_child_timeout_output_limit_and_http_stdio_parity` uses `ProcessLimits { timeout: 60s }` paired with `send_http_with_timeout(..., 65s)` for the compiled-binary healthy parity probe while preserving strict `150ms` timeout and `4096`-byte negative controls.
  - `docs/agent/error-recovery.md` (compiled into the binary via `assets/build/compress_constitution.rs`) adds explicit recovery sections for 2-step monotonic fixture-pin PRs vs `#2818` Layer B transitions (`#2871`, `#2882`), `LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD` / `TIMEOUT_UNDER_LOAD`, and `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT`.

## Exact Scoped Handoff Observation, Keyset Pagination & Order-Independent Causal Graph Architecture (#2881)

- **Exact read-only task lookup & `EACCES`-preserving backend/SQLite opening (`src/decapod/core/observability_projections/snapshot.rs`, `src/decapod/core/state_runtime.rs`, `src/decapod/core/dactyl_todo.rs`, `src/decapod/core/sidecar_state.rs`)**:
  - `open_sqlite_readonly_typed` and `resolve_data_root_readonly` probe `.decapod/data` and `decapod.db` with `fs::symlink_metadata` / `try_exists` rather than `Path::exists`, returning `SqliteOpenError::PermissionDenied` (`SQLITE_ACCESS_DENIED`) vs `SqliteOpenError::Unavailable` (`SQLITE_SOURCE_UNAVAILABLE`) vs genuine absence `Ok(None)`. `state_runtime::file_present_or_permission_denied` ensures `EACCES` on `.decapod/data/decapod.db` never causes `effective_state_backend_for_project` to silently flip an unmigrated legacy SQLite repo to `Sidecar`.
  - `load_raw_governance_json_readonly_typed` preserves `GovernanceReadError::{PermissionDenied, Unavailable}` separately from genuine absence.
  - `capture_observation_bounded_with` replaces unbounded `COUNT(*)` table scans in handoff observation with an O(1) file-state fingerprint (`compute_sqlite_file_state_fingerprint` hashing the 100-byte SQLite header/change counter, size/mtime, and bounded WAL/journal state) that detects cross-call mutations even when each read copies into a fresh read-only snapshot `TempDir` where `PRAGMA data_version` resets to `1`.
  - Exact task lookup uses `read_task_by_id_on_conn` (`SELECT ... FROM tasks WHERE id = ?1 LIMIT 1`), `SidecarStateRepo::get_task_readonly_offline` (strictly offline, zero writes/network), and `RemoteTaskReadAdapter::read_task_readonly` -> `DactylRemoteTaskReadAdapter::read_task_readonly` -> `DactylTodoStore::get_task_readonly` (`WHERE id = $1`, `AccessMode::ReadOnly`) without scanning 1024 rows; `read_tasks_readonly` discovery lists remain unchanged for other callers.
- **Single-observation coherent handoff & indexed keyset obligation pagination (`src/decapod/core/inquisition/handoff.rs`, `src/decapod/core/inquisition/coverage.rs`, `src/decapod/core/inquisition/delivery_chain.rs`)**:
  - `run_handoff_inquisition_with_remote_adapter` captures one bounded coherent observation, validates plan membership (`plan.state`, `plan.todo_ids`), binds the selected task's adopted intent strictly via `task.intent_anchor` validated against `governance.json`'s `intents` map (refusing sole/first map-key fallback and detecting conflicts against `trajectory.intent_id` with `AMBIGUOUS_INTENT_BINDING`), and passes pre-loaded coherent inputs (`CoherentCausalGraphInputs`) into `build_causal_graph_from_coherent_inputs`, `evaluate_coverage_on_graph`, and `evaluate_delivery_chain_on_graph`.
  - Scoped obligations are selected in SQL via `obligation_intent_ref_v1` (`WHERE intent_ref = ?1 AND status NOT IN ('met', 'closed') AND id > ?2 ORDER BY id ASC LIMIT page_size + 1`) with bounded BFS traversal of `obligation_edges` for permissible shared requirements (strictly read-only; zero `CREATE INDEX` or DDL). When `len > page_size`, page 1 emits `coverage.status = Partial`, `has_more = true`, and a MAC-authenticated `hc1.<hex>` cursor bound to `(repo_id, backend, task_id, intent_id, after_obligation_id, page_index, prior_delivered, state_fingerprint)`; page 2+ sets `complete_from_zero = false` so a tail page never claims complete-from-zero coverage, and mutations/scope changes/revoked access fail closed before returning rows.
  - Project-sidecar (`StateBackendKind::Sidecar`) and remote (`StateBackendKind::Cloud`) routes stay strictly isolated on their own stores with zero local SQLite substitution; unsupported obligation sources on those routes are reported explicitly (`SIDECAR_OBLIGATIONS_UNSUPPORTED`, `REMOTE_OBLIGATIONS_UNSUPPORTED`) rather than masked as empty `Complete`.
- **Order-independent causal graph binding & source-overflow surfacing (`src/decapod/core/causal_graph.rs`)**:
  - Eliminates map-enumeration `primary_intent_nid` fallback when multiple intents exist (`primary_intent_nid` is populated only when explicitly focused or when a single intent exists); `Task -> Intent` and `Obligation -> Intent` `DerivedFrom (ValidatedRef)` edges bind exclusively through exact `task.intent_anchor` / `obl.intent_ref` matches in `intent_node_ids`, while `obligation_edges` emit `DependsOn (ExplicitFk)`.
  - Detects task/obligation SQL source overflow past 128 (`LIMIT 129`) via `CausalGraph.source_truncated` + `TASKS_SOURCE_TRUNCATED` / `OBLIGATIONS_SOURCE_TRUNCATED` blind spots even when aggregate node/edge/row/byte budgets remain below caps, and `run_delivery_chain_inquisition` passes `focus_task_id: query.task_id` so Link 1 remains intact at row 129.

## Built-In Offline Constitution & `OVERRIDE.md` Preservation Architecture (#2803, #2767, #2832)

- **Build-time graph admission and single-source bundling flag (`Cargo.toml`, `assets/build/compress_constitution.rs`, `src/decapod/core/extracted_plugins.rs`)**:
  - `Cargo.toml` includes `"assets/constitution.json"` in `package.include` so packaged builds and `cargo package --offline --locked` carry the source graph.
  - `assets/build/compress_constitution.rs` reads `assets/constitution.json`, enforces `constitution_admission::validate(&input)`, verifies `core/DECAPOD` presence and namespace isolation (`docs/agent/*`, `core/KERNEL_ORIENTATION`), embeds all 241 base nodes plus `core/KERNEL_ORIENTATION` and `docs/agent/*`, retains `assets/constitution_directive_ids.json` for historical migration diagnostics, and emits `BUNDLED_CONSTITUTION_INCLUDED = true` and `BUNDLED_CONSTITUTION_NODE_COUNT = base_count`.
  - `extracted_plugins::is_bundled_constitution_enabled()` forwards directly to `core::assets::is_bundled_constitution_enabled()` instead of hardcoding `false`.
- **Non-shadowing resolution and fail-closed base requirement (`src/decapod/core/constitution_provider.rs`, `src/decapod/core/constitution_cli.rs`, `src/decapod/core/assets.rs`)**:
  - `constitution_provider::resolve_doc_for_repo` returns an active Memoria store hit when present, but falls through to admitted providers and the built-in Constitution on store miss so extension-only stores never shadow mandatory base directives while revoked/tampered pins still fail closed.
  - `assets::get_merged_doc` and `constitution_cli::run_constitution_cli` (`ConstitutionCommand::Get { resolved: true }`) both require a resolved base document before merging `.decapod/OVERRIDE.md`, matching `handle_constitution_get` RPC semantics and preventing override-only responses for missing base nodes.
- **Lossless markerless `OVERRIDE.md` custody and pre-cache directive validation (`src/decapod/core/assets.rs`, `src/decapod/core/docs_cli.rs`, `src/decapod/lib.rs`)**:
  - `assets::render_fenced_override_upgrade` returns `override_content.to_string()` unchanged when `OVERRIDE_BOUNDARY_MARKER` (`CHANGES ARE NOT PERMITTED ABOVE THIS LINE`) is absent, preventing `scaffold::blend_overrides` during `decapod init with` refresh from replacing handwritten files with `template_override()`.
  - `docs_cli::sync_override_checksum` checks `assets::is_unmarked_override_content(&raw_content)` first (returning `OverrideChecksumStatus::UnmarkedInactive` without updating the checksum cache) and invokes `assets::validate_override_structure(repo_root)?` before any `--force` or cache-hit short-circuit, preserving the last valid checksum whenever duplicate IDs, unknown directive IDs, unclosed fences, or org-overlay conflicts are present.

## Cross-Workstream Consolidation Architecture (Ring-0 Lineage, Zero-Dependency Advisory Budgeting & Sidecar Closure Hardening)

- **Ring-0 governed decision lineage without interactive plugin bloat (`src/decapod/core/decide_compat.rs`, `src/decapod/core/decide_compat/governed_lineage.rs`, `#2494`, `#2766`)**: Extracts `#2494`'s single-store governed decision adoption, owner-reserved A→B→A reversal, competing-branch recording, payload-archival preservation, and read-only governing/lineage resolution into `core::decide_compat::governed_lineage` (re-exported from `core::decide_compat`) while keeping `src/decapod/plugins/decide.rs` and interactive decision-tree wizards outside Ring-0.
- **Zero-dependency advisory token estimator (`src/decapod/core/docs.rs::estimate_advisory_tokens`, `#2572`, `#2766`)**: Replaces `tiktoken-rs` in `budget_advisory` with a deterministic lexical token counter (`encoding: "decapod-lex-v1"`) so `#2572`'s bounded advisory capsule budgeting works cleanly without re-adding `tiktoken-rs` to `Cargo.toml`, `Cargo.lock`, or `MODULE.bazel.lock`.
- **Idempotent completion replay & fail-closed cold prerequisite closure (`src/decapod/core/sidecar_state.rs::{repair_completed_task_proof, ensure_dependency_satisfied_for_completion, verify_dependencies_for_completion}`)**: Compares the complete proposed `TaskCompletionReceipt` against the existing receipt after revision verification before incrementing `proof_revision`, clears `migrated_no_proof` when verified commit-bound proof upgrades a migrated receipt, and resolves every prerequisite via cold archive verification rather than trusting bare `frontier.completed_ids` membership.
- **SDK conformance vs. signed release admission separation (`src/decapod/core/plugin_sdk.rs`, `src/decapod/core/marketplace.rs`, `#2764`, `#2836`)**: Separates local format checks (`artifact.sha256_format`, `valid_author_draft` / `conforming_dev_build`) from dual-root cryptographic release admission (`artifact.sha256_integrity`, `admitted_installed_release`), keeping `[plugins].enabled` strict for auto-routing (`#2816`) and `assets/tools/source_ci/health.sh` unmodified.
- **Trust/egress boundary registration (`docs/trust-and-egress-inventory.md`, `tests/trust_egress_gate.rs`)**: Registers `workspace_diagnostic.rs` and `workspace_gc.rs` in the network/egress inventory, admits RFC 2606 `.invalid` test sentinels (`local.decapod.invalid`, `remote.decapod.invalid`) and schema URI `slsa.dev`, and scopes the SSRF negative-control literal exemption strictly to `ADVERSARIAL_SSRF_VECTORS` in `src/decapod/core/extension_sdk.rs`.

## Reversible Opt-In `context.resolve` Display Projections (#2822)

- **Dedicated offline display-projection kernel (`src/decapod/core/context_display.rs`, re-exported via `src/decapod/core/rpc.rs`)**:
  - Operates strictly on the already authorized, redacted `context.resolve` / `context.scope` reply for a single request with zero cross-message state, zero network calls, and zero new crate dependencies.
  - `parse_json_value_strict` enforces bounded input size (`CONTEXT_DISPLAY_MAX_INPUT_BYTES = 512 KiB`), bounded nesting depth (`CONTEXT_DISPLAY_MAX_JSON_DEPTH = 64`), unique object keys at every nesting depth (rejecting duplicate-key smuggling), and no trailing tokens.
  - `compact_json_preserving_strings` removes RFC 8259 insignificant whitespace outside quoted strings while preserving exact object key order, exact number spellings, and every byte inside strings, and self-verifies decoded JSON equivalence.
  - `project_context_resolve_display` and `expand_context_resolve_display` enforce a fixed, code-owned, acyclic allowlist (`CONTEXT_RESOLVE_SAME_REPLY_COPIES`) covering only verbatim cloned fields between `result` and `context_capsule` (or `result/scoped_fragments`) with minimum compact size `CONTEXT_DISPLAY_MIN_SHARED_BYTES = 160`, exact value + serialized-byte equality, non-null guards, and immediate round-trip verification. Mandates, receipts, blockers, interlocks, security summaries, governed plans, knowledge, and `allowed_next_ops` remain directly readable at the primary paths in `reply`.
  - `render_context_resolve_display_json` applies explicit opt-in rendering at the CLI/RPC serialization boundary (`src/decapod/lib.rs::run_rpc_command`), guaranteeing `projected.len() < compact.len()` before emitting a `one_copy_display` envelope and automatically falling back to compact or original JSON on errors, `tier: "minimal"`, unsupported schemas, ambiguous input, failed round-trip, or payload expansion.
  - `verify_context_resolve_receipt`, `reject_display_only_for_authority`, `decode_context_resolve_reply_str`, and `parse_rpc_request` enforce non-authority of `display_only` envelopes so display projections can never verify as original receipts or substitute for original replies in write, replay, or proof paths.

## Governed Merged-Worktree Pruning (`#2845`) & Daemonless `flock` Validation Slot Coordination Architecture (`#2846`)

- **Fail-closed merged-worktree reclamation (`#2845`, `src/decapod/core/workspace_prune_merged.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/workspace_capacity.rs`)**:
  - `workspace_prune_merged::prune_merged_workspaces_with_process_dir` enumerates entries strictly inside canonical `<main_repo>/.decapod/workspaces/` (rejecting symlinks, non-registered directories, externally provisioned worktrees, the root checkout, and the worktree containing process `cwd`).
  - Eligibility requires all four checks to pass fail-closed: (1) registered Decapod-managed worktree, (2) clean working tree via `workspace::worktree_is_dirty`, (3) no matching active unexpired lease from `todo::list_active_unexpired_lease_refs` (which excludes `done`/`archived` tasks, `yielded`/`expired`/`released` lifecycles, and expired `fleet_coord::LeaseState::Expired` timestamps while keeping `Active` and legacy `Unspecified` leases protected), and (4) `git merge-base --is-ancestor <HEAD> <accepted_base>` against `origin/<base_branch>`, `origin/main`, or `origin/master`.
  - Apply mode invokes `git worktree remove` (never `--force`) followed by `workspace::prune_stale_worktree_config` (`git worktree prune`), preserving every non-eligible worktree.
  - `workspace_capacity::inspect_eligible_merged_hint` queries `workspace_prune_merged::inspect_merged_workspaces` when `WORKSPACE_DISK_SPACE_LOW` triggers, populating `AdmissionDiagnostics.{eligible_merged_worktrees, eligible_merged_reclaimable_bytes, prune_merged_hint}` and appending the `decapod workspace prune-merged --dry-run` hint.
- **Daemonless kernel `flock` validation slot coordinator (`#2846`, `src/decapod/core/validate_slot.rs`, `src/decapod/lib.rs`)**:
  - `ValidateSlotGuard` holds an open `File` with an exclusive `fs2::FileExt::try_lock_exclusive()` lock on `<slot_dir>/slot-<idx>.lock` and writes JSON `ValidateSlotMetadata` (`slot_index`, `pid`, `repo_root`, `branch`, `started_at_utc`); `Drop` clears metadata and unlocks, and the OS kernel auto-reclaims locks on `SIGKILL` with zero background daemon (`INV-DAEMONLESS`).
  - `list_active_slots` probes lockfiles non-blockingly via `try_lock_exclusive()`, immediately unlocking and ignoring stale/unlocked files while reading metadata only from actively contended locks.
  - `enter_validation_slot` runs in `lib.rs::run_validate_command` before local/remote validation dispatch: when `--wait-for-slot` (or `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS`) is active, `acquire_slot_blocking` waits up to the resolved validation timeout (`INV-BOUNDED-VALIDATE`) emitting periodic status lines on `stderr`; when disabled, it emits a non-blocking `stderr` notice if other active local PIDs hold slots and acquires an observational slot non-blockingly.

## Sidecar Plane 4 Witness Path Resolution (`#2851`)

- **Unified witness path routing (`src/decapod/core/action_admission.rs::{load_local_security_evidence, run_action_store_tx}`, `src/decapod/core/state_runtime.rs::witness_db_path_for_store`)**: Aligns security evidence readback and sidecar action-store transaction locking with `HostWitnessStore::open_for_store(store_root)` by routing through `state_runtime::witness_db_path_for_store(store_root)`, ensuring Plane 4 witnesses written to `<parent>/<project>.decapod/.local/witnesses.db` are observed by `verify_security_readiness_for_candidate` without requiring or creating `.decapod/data/witnesses.db`.

## Cold Sharded Task Archive Index, Bounded Frontier Closure Serialization, Exact Advice Trace & Governed A→B→A Decision Lineage (#2811, #2652, #2725, #2737, #2494)

- **Sharded cold task archive index, `MMBA0002` compaction & bounded frontier serialization (`#2811`, `#2652`, `#2725`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_backend.rs`, `src/decapod/core/memoria_cloud.rs`)**:
  - Maintains a sharded content-addressed exact-ID lookup tree under `note-data/index/tasks/<sha256[0..2]>/<sha256[2..4]>/<sha256(task_id)>.json` plus `note-data/index/tasks/_manifest.json` (`TaskArchiveIndexManifest`) updated atomically alongside `refs/decapod/governance/tasks` (including `prepare_task_archive_spec`, `record_completed_tasks_batch`, `repair_completed_task_proof`, `compact_completed_task_history`, and `rebuild_task_archive_index`) in both local Git sidecar and Memoria Cloud (`MemoriaCloudDriver::stage_unattached_commit_with_deletions`) modes.
  - `SidecarStateRepo::resolve_archived_task_exact` and pinned `load_completed_tasks_for_ids_at_oid` read the manifest + single sharded entry (`O(1)`, 2 objects / ~876 bytes) when complete, fall back to a bounded segment/archive scan (`DEFAULT_MAX_UNINDEXED_SCAN_SEGMENTS = 16_384`) when unindexed or incomplete, and distinguish `ExactArchivedTaskOutcome::{Found, AuthoritativeMiss, IncompleteHistory, UnavailableOrRestricted}` while normalizing restricted non-discoverability so unauthorized readers cannot probe whether a restricted task ID exists.
  - `compact_completed_task_history` seals older `.seg` files into chunked `MMBA0002` archives (`decode_mmba_v2_records`) while preserving every indexed entry; `rebuild_task_archive_index` reconstructs the full sharded index from cold segments and `MMBA0002` archives using the total receipt precedence order `(completed_at, final_revision, proof_revision, has_commit_bound_proof, recorded_at, record_id)`; `record_completed_tasks_batch` chunks receipts (`256` per `.seg`); and `list_completed_tasks` reads segment headers first for bounded recent-window listing.
  - `ActiveFrontierState` and `SidecarStatusReport` track `actual_closed_task_count`, `seeded_archive_count`, `migrated_terminal_count`, and `frontier_serialized_bytes` independently: `seed_sealed_glacier_archives` increments only `seeded_archive_count`, `seed_migrated_completed_ids` writes cold `migrated_no_proof = true` (`completed_at = 0`) receipts without bloating the hot frontier (which `dependency_readiness_from_snapshot` and `evaluate_receipt_proof_applicability_local` treat as unknown/missing proof rather than verified), and `prune_unreferenced_cold_completed_ids` bounds both `completed_ids` and `archived_ids` to IDs referenced by active tasks' `depends_on` edges (`O(|active| + |active_deps|)`), recovering unreferenced closed or archived prerequisites into the appropriate set on demand from the cold index during `add_task`, `add_tasks_batch`, `add_dependency`, and `complete_task*` while checking cold identity collisions on task creation.
  - `TaskCompletionReceipt` additively carries `migrated_no_proof: bool` and `decision_binding: Option<TaskDecisionBinding>` (`#[serde(default)]`), leaving `FrontierTask` untouched.
- **Read-only multi-route advice lineage & plugin review analyzer (`#2737`, `#2788`, `#2765`, `src/decapod/core/observability_projections/source_provenance/knowledge_trace.rs`, `src/decapod/plugins/memoria_bridge.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  - Dispatches `decapod data knowledge trace` in `lib.rs` pre-startup without acquiring a session or initializing any datastore, strictly routing across project `.decapod/memoria/` (`RepoMemoriaStore::trace_source`), local `<repo>.decapod` sidecar ControlPlane (`knowledge_stage_observations` + adopted decision streams, creating zero legacy `decapod.db`), or legacy SQLite (`decapod.db`), reporting `unsupported` for cloud backends and failing closed without cross-store fallback whenever a configured `.decapod/memoria/` reader is unavailable.
  - `knowledge_trace::record_item_application` and `ItemStageObservation` add optional `presentation_id: Option<String>` (`#2788`) across `.decapod/memoria/`, local sidecar, and legacy SQLite (with `EVENT_ID_CONFLICT` duplicate-ID payload protection), allowing `knowledge_trace::project` to separate distinct presentations (`"unknown"` when absent) while preserving historical exact use even after advice is superseded, archived, or suppressed.
  - `RepoMemoriaStore::trace_source` inspects active, archived, and restricted directories strictly read-only, maps `support_state` (`active|superseded|archived|suppressed`), collects visible local correction paths, walks two-hop `depends_on_ids` derivations, and flags `withheld_intermediate_detected` when a visible derived artifact depends on a restricted/unavailable intermediate without leaking restricted contents.
  - `knowledge_trace::analyze_trace_for_review` (`decapod.knowledge-trace-review.v1`, `#2765`) consumes a trace report as an explicit read-only compiled plugin analyzer flagging support-loss applications, withheld intermediates, missing presentations, and unattributed exposures without mutating stores or claiming readiness authority.
- **Single-store owner-reserved A→B→A decision reversal & competing-branch preservation (`#2494`, `src/decapod/core/decide_compat.rs`, `src/decapod/core/decide_compat/governed_lineage.rs`, `src/decapod/core/observability_projections/source_provenance.rs`)**:
  - Extends existing `decisions`, `nodes`, `node_edges`, `events`, and sidecar Plane 2 ControlPlane streams (`record_adopted_decision_sidecar`, `read_adopted_decisions_sidecar`, `record_decision_check_observation_sidecar`, `read_decision_check_observations_sidecar`) with zero parallel decision stores.
  - Fixes `read_adopted_decisions_readonly` to record `superseded_by_children: Vec<String>` so multiple competing children referencing the same predecessor never overwrite each other; adds `AdoptedDecisionStatus::Retired`, `AdoptedDecisionGovernanceMeta`, `DecisionProposalAccount`, `DecisionConsentAttestation`, and `GovernedDecisionAdoptionRequest`.
  - `submit_decision_proposal`, `reject_decision_proposal`, and `accept_governed_decision_adoption` enforce owner-reserved authority, SHA-256 proposal-digest consent binding (`compute_decision_proposal_digest`), non-empty reason, distinct decision IDs (rejecting replayed `D1` IDs), exact `expected_predecessor_record_id` fencing against stale races, and idempotent duplicate delivery (`idempotency_key`), while `record_competing_decision_branch` preserves unresolved competing heads without choosing by clock, arrival order, or text.
  - `resolve_governing_decision_readonly` and `explain_decision_lineage_readonly` separate (a) what governs at `as_of_ts` (honoring future effective dates, retirements with no replacement, and unresolved competing heads, with `former_rules_emitted_as_current = false`) from (b) why an earlier choice was made (preserving permitted rationale chains across `archive_decision_payload_preserving_lineage` with `payload_recreated_for_audit = false`); `source_provenance::project_decision_version_trace_as_of` honors `as_of_ts` and fails closed with `DECISION_TRACE_CONFLICT_UNRESOLVED` on unresolved competing branches.

## Ecdysis Migration Checkpoint Verification Alignment (#2833)

- **Consolidated witness-store checkpoint & receipt verification (`tests/ecdysis_v1_sidecar_empirical_eval.rs`)**:
  - Replaces legacy `.decapod/data/migration_checkpoint.json` file-existence checks in `eval_07_pristine_pre_v1_sqlite_migration_crash_resume_verify_rollback` and `eval_07b_100k_event_migration_crash_resume_parity_rollback` with `assert_interrupted_migration_checkpoint_in_witness_store` and `assert_completed_migration_state_in_witness_store`.
  - Directly inspects `<target_state_repo>/.local/witnesses.db` (`HostWitnessStore::open_isolated_if_exists` -> `read_host_meta(MIGRATION_META_NS, MIGRATION_CHECKPOINT_META_KEY | MIGRATION_RECEIPT_META_KEY)`) alongside `state_migrate::{has_migration_checkpoint, has_migration_receipt, is_migration_in_progress, assert_no_active_migration_for_mutation}` to confirm crash-resumable `MigrationCheckpoint` persistence (exact `MIGRATION_CHECKPOINT_SCHEMA`, `completed_tables.len() == 5`, intact backup SHA-256), fail-closed `MIGRATION_IN_PROGRESS` write fencing while interrupted, zero legacy JSON files in `.decapod/data/`, checkpoint deletion + `MigrationReceipt` persistence upon completion, and fence clearance after non-destructive `rollback_migration`.

## Marketplace plugin workflows

`src/decapod/core/marketplace.rs` reads a limited parameter stream and binds operation identity before requesting a fresh runtime grant. Legacy wrapped calls avoid double wrapping. Explicit and embedded operation names must agree. Existing admission, runtime confinement, output controls and final receipt checks still apply.

## Host Marketplace, Governed `decapod.plugin.rpc.v1` Execution & Canonical Replacement Architecture (#2765, #2768, #2816, #2803)

- **Three-state artifact provenance & offline `SKILL.md` conformance (`src/decapod/core/plugin_sdk.rs`)**:
  - Introduces `PluginArtifactState::{ValidAuthorDraft, ConformingDevBuild, AdmittedInstalledRelease}` stamped across `SkillPreviewReport`, `ExtensionLintReport`, `ExtensionSimulateReport`, `PluginReleasePackage::artifact_state()`, `InstallOperationResult`, `OfflineInstallReceipt`, and `OfflinePluginRunReceipt`, guaranteeing that local author/dev tooling never fabricates `admitted_installed_release`.
  - `preview_skill_markdown` parses strictly single-file UTF-8 `SKILL.md` frontmatter + body offline, rejecting directories (`SKILL_MULTI_FILE_PACKAGE_FORBIDDEN`), non-skill/script files (`SKILL_UNSUPPORTED_FILE`), local dependency links (`SKILL_LOCAL_DEPENDENCY_FORBIDDEN`), undeclared resources (`SKILL_UNDECLARED_RESOURCE_FORBIDDEN`), embedded scripts (`SKILL_SCRIPT_ARTIFACT_FORBIDDEN`), duplicate/ambiguous metadata (`SKILL_AMBIGUOUS_METADATA`), unsupported frontmatter keys (`SKILL_UNSUPPORTED_FRONTMATTER_KEY`), `grants_readiness: true` (`SKILL_GRANTS_READINESS_FORBIDDEN`), and secrets, while `evaluate_readonly_skill_rpc` exercises verified digests (`SKILL_DIGEST_MISMATCH` on change) through `decapod.plugin-capabilities.v1`, `decapod.plugin.rpc.v1`, and `#2782` inert continuation evaluation with zero command execution.
- **Single-flight, time-at-admission, cancellable acquisition (`src/decapod/core/marketplace.rs`)**:
  - `MarketplaceClient::acquire_listing_lock` serializes concurrent operations per listing via exclusive `fs2` locks under `<store_root>/locks/<listing>.lock`, allowing `install_internal` to deduplicate concurrent requests for the exact same `(version, target, account, device)` after on-disk SHA-256 verification with zero duplicate download.
  - Chunked loopback transfers poll cooperative `AtomicBool` cancellation (`MARKET_OPERATION_CANCELLED`), verify exact length + SHA-256 of both binary and declared `TargetResourceDescriptor` files in isolated staging dirs using monotonic `TMP_FILE_COUNTER` atomic temp files, and **re-sample `admission_now = self.now_secs()` after download completes** before dual-root `marketplace::admit_with_pins` so grants expiring mid-transfer fail closed while valid post-start grants succeed.
- **Single governed execution host & TOCTOU-proof mid-run refund isolation (`src/decapod/core/marketplace.rs::run_plugin`, `sync_project_plugins`, `verify_receipt_offline_in_store`)**:
  - Snapshots verified `artifact.bin`, `manifest.json`, and `resources/*` under listing lock, verifies pre-execution `Operation::Run` grant over exact bytes, stages an immutable `0500` ephemeral copy under `<store_root>/runtime-exec/exec-<pid>-<nonce>/plugin.bin` (re-hashing immediately before spawn so concurrent `update`/`remove` cannot swap launched bytes), executes with `.env_clear()`, minimal scrubbed env, zero-egress proxy/env markers, bounded concurrent stdout/stderr reader threads, wall-time kill, cooperative cancellation, and nested self-authorization/readiness rejection.
  - Performs a **post-execution revocation & fresh runtime-grant recheck** (`phase: "post_exec"`) BEFORE accepting results or persisting `OfflinePluginRunReceipt` (`decapod.plugin-run-receipt.v1` under `<store_root>/run-receipts/`), withholding results (`MARKET_RUN_REVOKED_MID_FLIGHT`) on mid-flight refunds/revocations while preserving unrelated creator plugins and enabling zero-execution, zero-network, zero-mutation offline verification (`verify_receipt_offline_in_store`) after uninstall.
- **Canonical route table & Ring-0 `watcher` restoration (`src/decapod/core/extracted_plugins.rs`, `src/decapod/core/watcher.rs`, `src/decapod/lib.rs`)**:
  - Restores `src/decapod/core/watcher.rs` as the 10th compiled Ring-0 kernel module (`decapod govern watcher run`), preserving `derived_release_candidate.rs` / `derived_release_evidence.rs` offline checks with zero optional binaries.
  - Replaces legacy `decapod.plugin.*` hints with `CANONICAL_REPLACEMENT_ROUTES` (19 audited entries covering all 18 baseline optional modules + `heartbeat`, 16 CLI prefixes, 12 RPC prefixes, and `ambient_learning`/`knowledge_outcome`), and wires `lib.rs` extracted CLI & RPC interceptors through `MarketplaceClient::run_plugin` honoring `.decapod/config.toml` `[plugins.provider_overrides]` with zero prefix-coincidence routing.

## Local Pre-Push Structural/`rustfmt` Preflight (#2848) & Release Archive CLI Surface Parity Architecture (#2849)

The host creates a private results directory and mounts it at `/out`. The
Linux probe runs as the host caller so both sides can manage nested output
without a privileged cleanup step (#2910). The reviewed source inventory
covers this helper independently of the release workflow digest.

- **Layered fail-fast local preflight (`#2848`, `src/decapod/core/validation_runtime/local_preflight.rs`, `src/decapod/core/validation_runtime/snapshot.rs`, `src/decapod/core/workspace.rs`, `src/decapod/lib.rs`)**:
  - `local_preflight::verify_governance_document_bytes` validates `.decapod/governance.json` for valid JSON object structure and required `claims`, `sections.plan`, and `sections.trajectory` objects (matching `assets/tools/source_ci/pre-build-validate.sh`), failing fast with `LOCAL_PREFLIGHT_GOVERNANCE_FAILED` and concrete `decapod govern artifacts claim` / `plan` / `trajectory` recovery commands.
  - `local_preflight::verify_rustfmt_for_changed_paths` checks whether any changed path in `accepted_base..HEAD` ends with `.rs`, verifies `Cargo.toml` exists at the repository root and `cargo` is available on `PATH`, and executes bounded `cargo fmt --all -- --check` (`<= 30s`, clamped to remaining budget) via `BoundedCommand::bounded_capture`; gracefully skips when `rustfmt` component is absent on a non-Rust host, and fails closed with `LOCAL_PREFLIGHT_FMT_FAILED` + offending file preview + `cargo fmt --all` recovery on formatting drift.
  - Enforced at both the CLI fast structural gate (`workspace::verify_fast_structural_readiness_prerequisites` when remote preflight is enabled, surfaced in `lib.rs` JSON `readiness.blockers[0].code`) and inside `SnapshotHost::stage()` immediately after `release_projection_drift` and strictly BEFORE `transport::accepted_target` / `transport::publish` (zero remote Git calls or pushes on failure). Passing local preflight returns `Ok(None)` and can never populate `verified_checks` or set `ready`/`publication_ready = true`.
- **Two-step release archive CLI parity gate (`#2849`, `assets/tools/verify_release_cli_parity.sh`, `src/decapod/core/readiness_profile.rs`, `tests/fixtures/release-cli-parity-2849.yml`, `.config/build/decapod.BUILD.bzl`)**:
  - `assets/tools/verify_release_cli_parity.sh` extracts `.tar.xz`/`.tar.gz`/`.tgz`/`.zip` release archives into a private `mktemp -d` (`umask 077`, cleanup trap), derives expected subcommands from baseline core commands (`ext`, `govern`, `workspace`, `validate`, `capabilities`, `todo`, `session`, `rpc`, `state`, `action`), optional `--source-cli src/decapod/cli.rs` (dynamically parsing every non-hidden `#[clap(name = "...")]` variant of `pub(crate) enum Command`), optional `--reference-binary`, and repeatable `--require-subcommand`, probes `--version`, `--help`, `capabilities --format json`, and `<cmd> --help` in a single native or `--docker-image` container pass, and validates every response fail-closed (emitting optional `decapod.release-cli-parity.v1` JSON receipts).
  - Step-1 controller admission pins `RELEASE_CLI_PARITY_WORKFLOW_DIGEST` (`sha256:4a573ff0e848cd659d5a7136e7efb3d2f869a5eeaf9c7d49e987e9b2de1e85cc`) in `readiness_profile::{reviewed_next_hop_workflow_digests, SourceInventory::validate_release_workflow_pair}` matching staged `tests/fixtures/release-cli-parity-2849.yml` while keeping active `.github/workflows/release.yml` untouched until the next controller release cuts.

### Intent-First Engineering, Clean-Clone Continuity & Everyday Prompt Documentation Architecture (#2668, #2828)

Aligns the public documentation surface (`README.md` and `docs/book/src/`) strictly with Decapod's architectural boundary: humans express intent through everyday prompts, install the binary once, and inspect committed repository state (Git, PRs, living specs, `.decapod/governance.json`, or Darkmatter), while coding agents autonomously drive Decapod's CLI, structured RPC, and transport adapters (`docs/agent/*.md`, `AGENTS.md`). Documents the complementary durable boundaries between Personal Memoria / authorized knowledge stores (informing intent without authority/proof), optional external issue trackers (intake/context only), and Decapod's repository-owned custody (`.decapod/governance.json` `raw_intent` vs `refined_intent`, constraints, decisions, trajectories, and commit-bound validation receipts), makes **The right to leave** concrete via plain-file clean-clone recovery grounded in `tests/replacement_agent_continuity_2619.rs`, and provides a plain-English FAQ (`docs/book/src/concepts/faq.md`) separating free offline core from opt-in extensions without altering any runtime behavior or storage schemas.

## Public Documentation Selective-Disclosure Boundary Architecture (`feat_01maw3st295xprdf`)

- **Interface-only hosted boundary in public docs (`docs/datastore-v2/{production-readiness-v0.137.0,relational-compaction,architecture,cloud-parity-and-boundaries,compaction-benchmarks-v0.141.0}.md`, `docs/encoding-compatibility.md`, `docs/security-assurance-matrix.md`, `docs/architecture/{governance-liveness-audit,darkmatter-readonly-contract}.md`, `docs/cloud-repository-billing.md`, `docs/book/src/reference/propodus.md`)**: Separates public client/wire contracts and truthful offline assurance classifications from private hosted implementation internals (Go/SQL source paths, internal migration numbers, private repo slugs/issues, and internal tracker numbers) with zero runtime code or dependency changes.
- **Automated selective-disclosure regression guard (`tests/doc_alignment.rs`, `tests/datastore_encoding_compat_1937.rs`)**: `find_public_doc_disclosure_violations` and `test_public_docs_selective_disclosure_boundary` recursively traverse public markdown surfaces and verify both synthetic restricted negative controls and legitimate public technical positive controls so future edits cannot reintroduce restricted private references.

## Work-Claim Coherent Observation, Archival Separation & Sidecar Commit-Bound Validation Proof Architecture (#2479, #2781)

- **Separated archival vs. completion frontier & deterministic receipt ordering (`src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_backend.rs`, `src/decapod/core/state_migrate.rs`)**:
  - `ActiveFrontierState` adds `archived_ids: BTreeSet<String>` (`#[serde(default)]`) so `SidecarStateRepo::archive_task` and `state_migrate::migrate_sqlite_to_sidecar` (`seed_migrated_archived_ids`) keep archived tasks strictly out of `completed_ids`.
  - `TaskCompletionReceipt` adds backward-compatible optional provenance fields (`verification_status`, `validated_commit_sha`, `validation_record_id`, `validation_record_digest`, `repository_identity`, `requirement_rule_id`, `requirement_version_id`) and monotonic `proof_revision: u64` (`skip_serializing_if = "is_zero_u64"`). `load_completed_tasks_map_at_oid` selects the latest receipt by total order `(completed_at, final_revision, proof_revision, has_commit_bound_proof, recorded_at, record_id)` so `repair_completed_task_proof` deterministically upgrades claimed-only or superseded proofs without mutating `completed_at` or `final_revision` and rejects archived tasks with `TASK_ARCHIVED_REQUIRES_HISTORY`.
- **Single-snapshot coherent work-claim projection across SQLite, Cloud, and Sidecar adapters (`src/decapod/core/fleet_coord.rs`, `src/decapod/core/work_claim.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/todo_state.rs`)**:
  - `DependencyReadinessState::Unobserved` replaces implicit `Ready` defaults on `WorkClaim` (`from_todo_with_lease`) and absent SQLite subject rows (`load_dependency_readiness`); `DependencyReadiness.state` requires explicit presence during JSON deserialization; `evaluate_dependency_readiness` preserves conflicting same-ID dependency observations order-independently.
  - `todo::get_work_claim_local` reads task and lease state in one SQLite row (`TaskObservation`) guarded by `PRAGMA data_version` (`stable_claim_observation`), isolating trajectory cookies to matching repository roots; task-only cloud reads project via `todo::task_only_work_claim` with `WorkClaimValidationStatus::Unknown` and `DependencyReadinessState::Unobserved`.
  - `todo_state::get_work_claim_state_for_root` performs a single control-ref refresh, pins `frontier/active`, `governance/tasks`, `governance/verification`, and `governance/requirements` OIDs, loads task/lease via `task_from_frontier_checked`, verifies ref OIDs did not shift mid-read (`WORK_CLAIM_OBSERVATION_CHANGED`), and evaluates prerequisites via `dependency_readiness_from_snapshot` (shared identically with `fleet_health_state`).
- **Plane 2 sidecar validation history & requirement applicability (`src/decapod/core/validation_history.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/todo_state.rs`)**:
  - `validation_history::history_is_cloud` now returns `selected.is_cloud()` exclusively, while `history_uses_sidecar` routes sidecar repos to Glacier `ControlPlane` streams `refs/decapod/governance/verification` (`append_validation_history_event`, `list_validation_history_events[_local]`, `push_governance_stream`) and `refs/decapod/governance/requirements` (`record_requirement_version`, `list_requirement_versions_local`, `effective_requirement_version[_local]`).
  - `ValidationBinding` and `CompletionRecord` carry optional `requirement_binding: Option<(String, String)>` (`skip_serializing_if = "Option::is_none"`). `evaluate_receipt_proof_applicability_local` and `check_sidecar_proof_applicable_for_completion` re-verify validation record presence, digest integrity, repository identity match, revocation/supersession dispositions (`ValidationProofDisposition`), and active requirement version applicability (`TaskRequirementSelector::InForceRule` vs. `PinnedVersion`) so isolated-environment proof persists across remote fetches and loses applicability immediately when revoked, superseded, or outpaced by a new effective requirement version.

## Native-Proof Materialization Budgets (#2817), Dual-Root Contract Transitions (#2818) & Go Verifier Scoping (#2821)

- **Differentiated bounded Git subprocess budgets (`#2817`, `src/decapod/core/native_proof.rs`, `src/decapod/core/native_proof/snapshot.rs`)**:
  - `Budget` classifies each local Git invocation via `classify_git_query(args)` into `GitQueryClass::Metadata` (`METADATA_GIT_QUERY_TIMEOUT = 60s`) vs `GitQueryClass::Materialization` (`MATERIALIZATION_GIT_QUERY_TIMEOUT = 300s` for `bundle create|unbundle|verify`, `archive`, `checkout`, `read-tree`, `hash-object`, `index-pack`, `pack-objects`, and `unpack-objects`).
  - `Budget::git_timeout_for(args)` always computes `self.remaining()?.min(cap)` so heavy materialization operations on multi-GiB packfiles never exceed the outer suite/snapshot deadline while avoiding spurious 60s timeouts under load.
  - Both `Budget::git_accepted` and `Budget::git_stream_stdout` map `Termination::TimedOut` -> `io::ErrorKind::TimedOut` and `Termination::Cancelled` -> `io::ErrorKind::Interrupted`, formatting `"bounded material Git query failed: <Termination> (subcommand='<args[0..2]>', class=<metadata|materialization>, exit=<code?>, elapsed_ms=<ms>, timeout_ms=<ms>)"`.
- **Exact-tuple Layer B contract-transition resolution (`#2818`, `src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/plugins/policy.rs`)**:
  - Reuses Decapod's existing out-of-tree policy grant & 5-way separated `ConsumedTransitionReceipt` persistence (SQLite `.decapod/data/decapod.db` and Memoria sidecar Plane 3 `PolicyGrantStore`) with an additive optional `contract_transition: Option<DualRootContractTransitionPayload>` field and scope-wide active approval lookup (`live_approvals_for_scope_on_conn`, `live_approvals_for_scope_state`).
  - `resolve_dual_root_contract_transitions` evaluates `DECAPOD_CONTRACT_TRANSITION_APPROVAL` (failing closed immediately if explicitly supplied and invalid) and re-verifies persisted `repo.pr-readiness.v1.contract-transition` receipts fail-closed against live `(accepted_base_sha, candidate_head_sha)`, trusted maintainer signers strictly from `{accepted_base_sha}:.decapod/repository-policy-signers.json` (or machine-local `~/.config/decapod/maintainer-signers.json` outside CI), live candidate blob SHA-256 digests (`committed_blob_sha256`), and non-agent human principal checks (`validate_human_authorizing_principal`).
  - `DualRootBaseVerification` preserves `original_base_verifier_paths`, sets `base_verifier_paths = original_base_verifier_paths \ retired_verifier_paths`, and retains `retired_verifier_paths`, `contract_transitions`, and `rejected_contract_transitions`.
  - `execute_dual_root_base_verifiers` re-verifies every retired replacement file's SHA-256 directly on disk (`O_NOFOLLOW`, `verify_retired_verifiers_on_disk`) in both worktree and `pass1_snapshot`, writes `dual-root-contract-transition.json` into the evidence directory, overlays only remaining unretired paths (plus `package.json` scripts unconditionally when `overlay_package_json_scripts` is true), and leaves Pass 2 (`execute_native` -> `native_proof::run_native`) running 100% of required proof commands against the candidate replacement verifier. `finalize_report` embeds `dual_root_contract_transitions` inside `completion/native-readiness-receipt.json` before hashing `receipt_hash`.
- **Go recursive package-selector & verifier-closure scoping (`#2821`, `src/decapod/core/repository_profile.rs`)**:
  - `go_recursive_package_selector_root` parses Go wildcard selectors (`...`, `./...`, `<dir>/...`, `./<dir>/...`, `<dir>/.../<suffix>`) in both `missing_legacy_runner_entries` (retaining `build`, `go-vet`, `go-test`, and subtree commands in `intact_accepted_commands` while still flagging nonexistent `<dir>` prefixes) and `candidate_command_path_tokens`.
  - `collect_suite_runner_changed_test_paths` distinguishes dedicated verifier directories (`tests/`, `test/`, `scripts/`, `tools/`, `*/tests/`, `*/__tests__/`) from mixed package/source directories passed to generic suite runners (`go test ./internal/backend`), filtering mixed directories strictly via `is_test_suite_file_path` (extended to cover Go `testdata/` fixtures alongside `*_test.go` and other test conventions) so Pass 1 never reverts candidate production files.

## Sidecar Post-Transition Version Recording & Fail-Closed Migration Diagnostics (`#2725`, `src/decapod/core/migration.rs`, `src/decapod/lib.rs`, `src/decapod/core/todo.rs`)

- **Non-SQLite sidecar version-transition path (`migration::record_sidecar_version_transition`, `lib.rs::should_record_sidecar_version_transition`, `todo::is_mutating_command`)**:
  - Sidecar-backed repositories (`!local_sqlite_startup && !configured_backend.is_cloud() && state_runtime::is_state_project(&workspace_root)`) record binary version transitions in `.decapod/managed/version_counter.json` on `decapod activate`, existing-project `decapod init` refresh, and eligible mutating governed commands without calling `ensure_local_sqlite_runtime`, `initialize_all_dbs`, or creating `.decapod/data/decapod.db`.
  - Read-only commands (`system migrations`, `state status`, `validate`, `version`, `eval`, `workspace status`, `todo list`/`get`/`show`/`claim-status`/`work-claim`/`fleet`/`presence`) never write `version_counter.json` or initialize storage.
- **Fail-closed migration artifact custody (`migration::{validate_managed_migration_ledgers_readonly, touch_generated_version_counter, load_applied_migrations}`)**:
  - All write paths validate `version_counter.json`, `applied.json`, and `catalog.json` via `read_json_artifact_readonly` (checking regular-file non-symlink metadata, size bounds, and valid JSON) before mutating any file, failing closed with `VERSION_COUNTER_INVALID`/`VERSION_COUNTER_UNAVAILABLE`, `APPLIED_LEDGER_INVALID`/`APPLIED_LEDGER_UNAVAILABLE`, or `MIGRATION_CATALOG_INVALID`/`MIGRATION_CATALOG_UNAVAILABLE` rather than overwriting corrupt state.
  - At steady state (`last_seen_version == DECAPOD_VERSION`), `touch_generated_version_counter` is an idempotent no-op that preserves `version_count` and on-disk bytes.
- **Truthful sidecar read-only inspection (`migration::inspect_migration_state_at`)**:
  - When `state_runtime::is_state_project(governance_root)` is active with zero `.decapod/data/decapod.db`, zero `LEGACY_LOCAL_DATABASES`, and no pending legacy todo reconciliation, absent SQLite-only `applied.json`/`catalog.json` ledgers do not fabricate `APPLIED_LEDGER_ABSENT`, `CATALOG_ABSENT`, or `MIGRATIONS_PENDING` debt.
  - Genuine legacy SQLite database artifacts (including unretired `decapod.db` or any `LEGACY_LOCAL_DATABASES` entry alongside a sidecar) still emit `LEGACY_DATABASES_PRESENT` with `action_required = true`, and corrupt/unreadable migration artifacts always preserve their blocking error codes.

## Container policy refs for local validation (#2785)

The container runner prepares a temporary read-only Git view with the captured commit, its root tree, the governance directory tree and the configuration blob. It creates both branch names from the accepted base configuration. One serves the canonical local repository resolver. The other serves accepted policy lookup. Neither reads the proposed branch or copies the host ref namespace.

## Provisional Offline Lease Reconciliation & Spec-Review Fingerprint Diagnostics (#2801, #2658)

- **Automatic provisional lease cleanup on authoritative remote CAS (`#2801`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/validate.rs`)**:
  - `SidecarStateRepo::clear_provisional_lease_if_present` atomically deletes any local `refs/decapod/provisional/leases/<task-id>` ref via `atomic_update_refs_local` whenever `claim_task` or `release_lease` succeeds with `LeaseAuthority::RemoteCasAuthoritative` (and when `release_task_by_actor` releases an offline-only provisional lease while online), preventing stale local provisional refs from blocking publication after connectivity returns.
  - `validate.rs` and `sidecar_state.rs` emit actionable `PROVISIONAL_LEASE_UNRECONCILED` recovery guidance pointing directly to `decapod state reconcile-leases`.
- **Self-referential metadata exclusion & `STALE_SPEC_REVIEW` diagnostics (`#2658`, `src/decapod/core/project_specs.rs`)**:
  - `is_self_referential_governance_or_spec_meta_path` excludes `.decapod/managed/governance-document.lock` and `.decapod/generated/` alongside `.decapod/governance.json`, `.decapod/managed/.manifest.json`, and `.decapod/managed/specs/*`, keeping `compute_diff_fingerprint` invariant across governance lockfile and metadata updates between working-tree (`None`) and committed (`Some("HEAD")`) evaluations.
  - Both `evaluate_spec_materiality` and `verify_publication_spec_reviews` include `base_ref` and `head_ref` (`WORKTREE` when `None`) in `STALE_SPEC_REVIEW` error messages for immediate root-cause diagnosis.

## Remote knowledge revision (#2795)

The cloud command resolves repository identity and uses the existing noninteractive read path in `src/decapod/core/cloud_client.rs`. Memoria requests one exact ref through its configured transport. The command never publishes or updates a local ref.

The packaged command uses the registry release of `memoria-core` 0.5.5. Only Memoria depends on `dactyl-db` 0.30.3. Cargo and Bazel must resolve the same archives. The `supabase-cloud` feature enables the provider through Memoria. A successful read establishes ref identity only. Reconstruct and verify the graph separately before admitting a revision.

### Docker lifecycle build time (#2642)

The real Docker lifecycle check runs in one hosted job. A cold build of the test executable shares its time allowance with image preparation, interruption of the parent process, recovery and evidence upload. This controller update recognizes the exact successor workflow before activation. Both digests select separate consumer and library jobs.

## Advisory excerpt accounting

The RPC applies an optional token limit after resolution and before projecting fragments into the standard, minimal and full results. Whole excerpts preserve source identity and resolver order. The embedded cl100k_base counter encodes each excerpt as ordinary text. Binding fragments, mandates and the separate governance and repository summaries stay outside this limit. The existing byte and envelope limits still apply.

## Spec review during accepted merges (#2658)

For a live review during a merge, Git still reports the first parent as HEAD. When MERGE_HEAD resolves to the exact accepted commit and the index has no unresolved entries, use that commit as the merge base. Explicit revisions continue to use their own ancestry. Keep the existing path, mode and content comparison intact.

## First sidecar publication and completion reads (#2800)

When a fresh control-ref fetch finds no staged control refs and the local frontier is an empty root, the first task commit retains that local parent. Its atomic remote update requires an absent frontier. The local mirror compares against the original root. Subsequent updates compare against the accepted tip.

## Stable review across Git sidecar heartbeats (#2596)

A lease has a live deadline and a deadline used to identify its checkpoint. On the first extension in a generation the sidecar saves the preceding deadline as an optional `heartbeat_anchor` in the same `lease.json` compare-and-swap. Further heartbeats preserve it. An older record without this field uses its current deadline. The execution and validation checkpoint digests use that original deadline. Generation-changing renewal clears it. A new lease begins without an anchor.

Both heartbeat writers preserve the longer deadline. Live custody checks, remaining time, resource locks and claim status use the actual expiry. The anchor cannot authorize execution or revive an expired lease.

## Sidecar task lease conflicts (#2799)

The sidecar decides a claim from the task lease ref. When another agent holds an active lease, the decision carries that observation’s holder and generation to the CLI. A second read could describe a later lease. The storage trait continues to return a validation error for this refusal.

## Sidecar `todo.claim` / `todo.release` Conflict Context Resolution & Remote-Tracking CAS Alignment (`src/decapod/core/todo_state.rs`, `src/decapod/core/sidecar_state.rs`)

- A held task lease returns the deciding observation through `ClaimDecision::Held`. In the validation-error fallback, `claim_task_state` reads task context through `sidecar.get_task(id)` after attempting a control-ref refresh on remote `CAS_CONFLICT:`. A later read cannot establish who held the lease at refusal. The multi-ref CAS checks remain authoritative.
- **Remote-tracking CAS expectation alignment (`SidecarStateRepo::align_op_for_remote_cas`, `to_remote_tracking_ops`, `execute_multi_ref_cas`)**: Because `#2786`'s staged `fetch_control_refs` intentionally preserves local `refs/decapod/*` across unseeded or behind remotes under `refs/remotes/<remote>/decapod/*`, `execute_multi_ref_cas` aligns each remote push CAS `expected_old_oid` with the actual remote-tracking ref when the remote is unseeded (`None`) or a strict ancestor of local (`is_commit_ancestor`), and mirrors successful remote pushes back into `refs/remotes/<remote>/decapod/*` without weakening remote CAS exclusivity.

## Typed password scans in large files (#2814)

Gatekeeper locates typed password declarations with a linear scan across the entire file. It checks each initializer at the end of the matching declaration prefix, preserving multiline matches. The prefix and both initializer patterns participate in the detector fingerprint.

## Git discovery during journal updates (#2805)

Workunit journal updates repeatedly resolve the main workspace and state target. Both paths inspect the canonical directory and its ancestors for Git markers before launching subprocesses. A standalone directory with no markers uses the existing non-repository result.

## Tier 1 Legacy Rip-Out Architecture (#2803)

- **Irreversible slim-kernel plugin boundary (`src/decapod/plugins/mod.rs`, `src/decapod/subsystems.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/{rpc,validate,todo,workspace,inquisition/impact,extracted_plugins}.rs`)**:
  - Physically deletes all 18 legacy bundled plugin modules (`eval`, `decide`, `aptitude`, `ambient_learning`, `reflex`, `internalize`, `lcm`, `cron`, `primitives`, `selective_test`, `knowledge_outcome`, `map_ops`, `context`, `watcher`, `workflow`, `archive`, `feedback`, `gatling`; `20,504 LOC`, `770,500 B`) and removes every `#[cfg(feature = "legacy-bundled-plugins")]` dispatch arm, subsystem initializer, schema catalog entry, and validation hook.
  - Retains unconditionally: the 9 Ring-0 kernel plugins (`container`, `doctor`, `federation`, `federation_ext`, `health`, `knowledge`, `memoria_bridge`, `policy`, `verify`), `core/decide_compat.rs` (read-only historical replay), `core/watcher.rs` (mandatory offline one-shot `decapod govern watcher run` observation emitting the canonical `watcher.run` event so `assets/tools/source_ci/health.sh` and `decapod govern health summary` work on plugin-free installations without silently swallowing real probe failures), and `core/extracted_plugins.rs` (unconditional `OPTIONAL_PLUGIN_NOT_INSTALLED` / `DEPRECATED_COMMAND_REMOVED` interception for extracted optional plugins and extended `govern watcher <subcommand>` commands with `decapod plugin install <plugin_id>` remediation).
- **Dependency & build-script simplification (`Cargo.toml`, `Cargo.lock`, `MODULE.bazel.lock`, `assets/build/compress_constitution.rs`)**:
  - Deletes `tiktoken-rs`, `legacy-bundled-plugins`, and `bundled-constitution` from `Cargo.toml` and resynchronizes `Cargo.lock` and `MODULE.bazel.lock`.
  - `assets/build/compress_constitution.rs` unconditionally embeds only `assets/kernel_orientation.json` (`core/KERNEL_ORIENTATION`), `docs/agent/*.md`, `assets/constitution_directive_ids.json`, and bounded `CHANGELOG.md`, emitting constant `BUNDLED_CONSTITUTION_INCLUDED = false` and `BUNDLED_CONSTITUTION_NODE_COUNT = 0`. `assets/constitution.json` stays on disk (excluded from `Cargo.toml` `include`) solely for `.github/workflows/constitution-sync.yml` (`constitution-schema`) and `tests/constitution_memoria_qualification_2767.rs`.
- **Bazel & Cargo test hygiene (`tests/plugins/{aptitude,decide,internalize}.rs`, `tests/`)**:
  - Deletes 8 legacy-only integration test suites and replaces `tests/plugins/{aptitude,decide,internalize}.rs` with slim extracted-plugin contract assertions so `//:plugins_{aptitude,decide,internalize}_tests` remain green under `selective-plugins` with zero `legacy-bundled-plugins` dependencies.

## Completion, proof and current custody (#2479, #2781, #2596)

`core/todo_state.rs` projects lifecycle from the frontier and uses the shared dependency evaluator. A completion ID carries no revision-bound verification. `core/work_claim.rs` leaves prerequisite state unavailable until a reader supplies a graph result. The task and its dependency edges use the same frontier in `sidecar_state.rs::task_with_frontier`, including the read for execution custody. Only that task needs a lease lookup. No additional proof store is created. The CLI adds the disk observation when formatting storage output, preserving the Rust storage report shape.

## Worktree registration during custody recovery (#2798)

`core/workspace.rs::is_registered_worktree_id` reads one NUL-delimited Git inventory. It compares device and inode before consulting the full checkout identity. Failure to establish whether a matching directory remains bound preserves the previous binding. No cross-invocation inventory is retained.

## Local setup and lease handoff (#2755, #2589, #2780)

In `core/fleet_workforce.rs`, the compiler and verifier share one checked successor calculation. In `run_init_apply_with_verbosity`, both setup modes inspect the same selected entrypoints before moving files. A pre-existing backup stops replacement. The configuration reference describes the reserve applied by `core/workspace_capacity.rs` to a new workspace. Storage feedback uses the last locally resolved default base and the existing disk floor calculation. Allocation separately checks the selected commit.

## Local Sidecar Consolidation, Bounded Host-Local Footprint, Staged Multi-Machine Sync & Offline Plugin Provenance (#2773, #2648, #2770, #2772, #2775)

## Immutable Memoria Constitution Store & Wave 2A/2B Unified Architecture (#2767, #2766)

- **Wave 2A + Wave 2B unified control plane (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/extension_sdk.rs`, `.config/build/decapod.BUILD.bzl`)**:
  - Combines Wave 2A optional discovery (`[capabilities]`), machine leases (`[machines]`), marketplace installer (`core/marketplace.rs`), plugin SDK (`core/plugin_sdk.rs`), and continuation protocol (`observe_delta`) with Wave 2B slim kernel (`#2766`) and Constitution provider (`[constitution]`, `#2767`) in `DecapodProjectConfig` and `ALLOWED_PLUGIN_RPC_METHODS` (`capabilities`, `observe_graph`, `observe_delta`, `health`, `constitution.{metadata,list,get,search,links}`).
- **JSON-to-Memoria corpus builder & strictly read-only pinned reader (`src/decapod/core/constitution_memoria.rs`)**:
  - `convert_constitution_json_to_memoria_repo` converts `assets/constitution.json` (241 nodes) or synthetic JSON fixtures into a canonical bare Git Memoria repository using `memoria-core = "=0.5.0"` (`Graph`, `Datagram`, `Metadata`, `AuxiliaryRecord`, `commit_files_to_writer_ref`), mapping every node to deterministic 1-based `u32` IDs with `graph.aliases[external_id] = node_id`, 14D wire metadata, typed edges (`depends_on`, `informed_by`, `applicability`, `partial_exception`, `supersedes`, `supported_by`, `overrides`, `derived_from`), and an Ed25519-signed `ConstitutionCorpusManifest` (`decapod.constitution.memoria-corpus.v1`).
  - `ReadOnlyConstitutionStore::open_pinned` opens `store_home/repo.git` strictly read-only at `manifest.canonical_revision` via `GitBatchReader::open`, verifying Ed25519 signature, schema semver compatibility (`compat_min..=compat_max`), commit/tree OID parity, zero unauthorized loose files, every v2 `Datagram::decode`, every `AuxiliaryRecord::verify_integrity` (`body_sha256`), forbidden authority fields, and recomputed `content_digest_sha256`.
  - `stage_and_activate_corpus`, `rollback_active_corpus`, `restore_corpus_revision`, `revoke_corpus_revision`, `uninstall_active_corpus`, `admit_active_revision`, and `verify_historical_revision` manage atomic staging in `<parent>/.constitution-staging/<rev>-<nonce>` and CAS ref promotion (`refs/decapod/constitution/active`, `refs/decapod/constitution/revisions/<rev>`) via `atomic_update_refs_local`, preserving historical revisions across upgrades, revocations, and uninstalls.
  - `constitution_provider.rs` and `constitution_cli.rs` (`get`, `list`, `search`, `links`, `provider status`) resolve from the active read-only Memoria store first while preserving offline `core/KERNEL_ORIENTATION`, embedded `docs/agent/*.md`, and `.decapod/OVERRIDE.md` composition via `assets::get_merged_doc`.

## Slim Local Kernel & Signed Constitution Provider Architecture (#2766, #2767)

- **Build-time payload separation (`Cargo.toml`, `assets/build/compress_constitution.rs`, `assets/kernel_orientation.json`, `assets/constitution_directive_ids.json`, `assets/fixtures/constitution_synthetic.json`, `.config/build/decapod.BUILD.bzl`, `MODULE.bazel.lock`)**:
  - Adds opt-in, default-off Cargo features `legacy-bundled-plugins = ["dep:tiktoken-rs"]` and `bundled-constitution = []` while keeping `default = ["supabase-cloud"]`, removing `tiktoken-rs v0.9.1`, `bstr`, `lazy_static`, and `rustc-hash` from both Cargo default builds and `MODULE.bazel.lock`, and replacing `assets/constitution.json` in `package.include` with `assets/kernel_orientation.json`, `assets/constitution_directive_ids.json`, and `assets/fixtures/**`.
  - Splits `assets/build/compress_constitution.rs` into always-embedded slim assets (`core/KERNEL_ORIENTATION`, `docs/agent/*.md`, `CHANGELOG.md`, `HISTORICAL_CONSTITUTION_DIRECTIVE_IDS`) and feature-gated legacy `assets/constitution.json` (`CARGO_FEATURE_BUNDLED_CONSTITUTION`), emitting `BUNDLED_CONSTITUTION_INCLUDED` and `BUNDLED_CONSTITUTION_NODE_COUNT` alongside `assets::{KERNEL_ORIENTATION_ID, kernel_orientation_version, kernel_orientation_sha256, active_orientation_id, is_bundled_constitution_enabled, bundled_constitution_node_count}`.
- **28-module kernel boundary, historical read-only shims & typed migration interception (`src/decapod/plugins/mod.rs`, `src/decapod/subsystems.rs`, `src/decapod/core/extracted_plugins.rs`, `src/decapod/core/decide_compat.rs`, `src/decapod/core/{todo,workspace,validate,rpc,inquisition/impact,inquisition/handoff,observability_projections/{supervisory,source_provenance}}.rs`, `src/decapod/{cli,lib}.rs`)**:
  - Unconditionally compiles the 9 mandatory kernel plugin modules (`policy`, `verify`, `container`, `health`, `doctor`, `memoria_bridge`, `knowledge`, `federation`, `federation_ext`) plus `core/agent_eval.rs`, deletes dead `src/decapod/plugins/heartbeat.rs`, and gates all 18 optional plugin modules and their 7 SQLite table initializers behind `#[cfg(feature = "legacy-bundled-plugins")]`.
  - Retains pure read-only SQLite provenance readers (`core/decide_compat.rs::{AdoptedDecisionRecord, MaterialDecisionRecord, LessonRegressionBinding}`) for offline historical replay across `supervisory.rs`, `source_provenance.rs`, and `handoff.rs`, provides a deterministic static fallback in `core/inquisition/impact.rs`, and keeps lightweight manifest verification in `core/validate.rs`.
  - Intercepts removed optional CLI invocations and RPC ops in `lib.rs` via `core::extracted_plugins::{diagnose_extracted_cli_args, diagnose_extracted_rpc_op}` before generic parse errors so callers receive deterministic `OPTIONAL_PLUGIN_NOT_INSTALLED` / `DEPRECATED_COMMAND_REMOVED` remediation JSON/text.
- **Versioned Constitution Content Provider runtime (`src/decapod/core/constitution_provider.rs`, `src/decapod/core/extension_sdk.rs`, `src/decapod/core/{constitution_cli,docs,docs_cli,validation_epoch,agent_interop/mcp}.rs`)**:
  - Extends `ALLOWED_PLUGIN_RPC_METHODS` with 5 read-only methods (`constitution.info`, `constitution.list`, `constitution.get`, `constitution.search`, `constitution.links`) executed over scrubbed-environment, bounded-output stdio JSON-RPC (`decapod.plugin.rpc.v1`) against compiled, Ed25519-signed plugin binaries validated via `verify_extension_manifest`.
  - Resolves Constitution requests in `resolve_doc_for_repo` / `resolve_provider_for_repo` against `[constitution]` pins in `.decapod/config.toml` (honoring revocation state, exact version + content SHA-256 pins without silent substitution, schema/scope/size/data-only validation, and `.decapod/OVERRIDE.md` overlay composition), while decoupling `docs ingest`, `ConstitutionalAwarenessRecord` (`orientation_doc_id`, `orientation_digest`, `constitution_provider_digest`), `validation_epoch`, `agent.init`, `context.resolve`, MCP resources (`decapod://constitution/core/KERNEL_ORIENTATION`), and entrypoint validators so zero-plugin repositories operate cleanly offline.

## Cloud Crate-Graph Inversion & Unified Memoria Cloud Architecture (`#2725` Part 2)

- **Single-hop inverted crate graph (`Cargo.toml`, `Cargo.lock`, `src/decapod/lib.rs`, `assets/tools/cascade-upgrade-deps.py`, `tests/release_dependency_policy.rs`)**:
  - `Cargo.toml` drops direct `dactyl-db` and pins `memoria-core = { version = "=0.5.0", features = ["cloud-dactyl", "data-handler-sqlite", "data-handler-neon"] }` (with `supabase-cloud = ["memoria-core/data-handler-supabase"]`), making `dactyl-db = "0.30.0"` strictly a single transitive dependency owned by `memoria-core`.
  - `src/decapod/lib.rs` exports `pub use memoria_core::data_handler;` and `pub use memoria_core::data_handler as dactyl_db;`; all internal `src/` and `tests/` modules import relational SQLite/Dactyl types through `memoria_core::data_handler::*` rather than a direct `dactyl_db` crate edge, keeping legacy SQLite transition support (`DactylBridge` / `DbBroker`) isolated behind `memoria-core::data_handler`.
  - `assets/tools/cascade-upgrade-deps.py` (`v2`) manages `memoria-core` directly in `Cargo.toml` (`DIRECT_CARGO_TOML_DEPS = ("memoria-core",)`, `cargo update -p memoria-core`) while still deriving, verifying, and synchronizing transitive `dactyl-db` across `Cargo.lock`, `tests/release_dependency_policy.rs`, and `.decapod/managed/specs/INTERFACES.md`.
- **Unified `MemoriaCloudDriver` & `SidecarStateRepo` cloud mode (`src/decapod/core/memoria_cloud.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_runtime.rs`)**:
  - `MemoriaCloudDriver` wraps `Arc<dyn memoria_core::storage_backend::MemoriaStorageBackend>`, instantiating `CloudObjectStoreBackend<DecapodCloudRpcTransport>` in live mode (and supporting an explicit test-only backend registry and `InMemoryCloudWireTransport` for offline deterministic suites).
  - `DecapodCloudRpcTransport` wraps `memoria_core::dactyl_transport::DactylCloudTransport` constructed from `cloud_client::connect_control` (preserving DPoP signing via `container_signer` with `cloud-memoria-write`/`cloud-memoria-read` and `propodus_memoria_write_v1`/`propodus_memoria_read_v1` admitted), maps 401/`PGRST301` authentication failures to `RestartRequired` via `cloud_client::record_rejected_credential_for_identity` without leaking raw backend detail, and distinguishes 403 authorization denials fail-closed.
  - `SidecarStateRepo` adds `cloud: Option<Arc<MemoriaCloudDriver>>` with `open_cloud_memoria`, `is_cloud_memoria`, `requires_git_gates`, and `cloud_driver`. In cloud mode, all ref resolution, blob read/write, commit tree manifests, Glacier v2 `RecordLookupRow` indexing (with content-addressed `object_key` binding for 1-RTT `RecordLookupQuery { include_objects: true }`), multi-ref CAS (`AtomicCommitRequest`), hash-chained ledgers (`append_ledger`/`stream_ledger`), and 1 MiB chunked archive sealing/reassembly (`seal_chunked_archive`/`read_reassembled_archive`) dispatch directly through `MemoriaCloudDriver` with zero `git` subprocesses and zero local `<repo>.decapod` or `decapod.db` files.
- **Git-gate removal & runtime routing isolation (`src/decapod/core/{broker,cloud_client,cloud_context,cloud_session,todo,todo_state,validate}.rs`, `src/decapod/plugins/{knowledge,policy,memoria_bridge}.rs`)**:
  - `resolve_darkmatter_identity` and `SessionStore::for_project_in` resolve project identity from `.decapod/config.toml` (`product_name` or directory name) when `.git` is absent, removing the mandatory Git-repo gate for Darkmatter projects while retaining Git remote resolution when present.
  - `state_runtime::{is_memoria_backed_project, is_memoria_backed_store_root, open_memoria_state_for_project, open_memoria_state_for_store}` and `DbBroker::is_memoria_backed` unify `StateBackendKind::Sidecar` and `StateBackendKind::Cloud` across `todo`, `knowledge`, `policy`, `memoria_bridge`, and `validate`.
  - `todo::run_todo_cli_in_workspace` routes active Darkmatter/Cloud workspaces through `open_memoria_state_for_project` while `todo_state::state_runtime_for_project` stays scoped to `is_state_project` so mixed-worktree local overrides under a cloud root honor the invoking workspace's local backend without unintended cloud fallback.

## Embedded `decapod memoria` CLI & Version/Capability Discovery Architecture

- **Acyclic crate layering (`Cargo.toml`, `src/decapod/core/memoria_cli.rs`)**:
  - `decapod` depends exclusively on the published pure-Rust `memoria-core` library (`memoria-core = "=0.5.0"`, which has zero Cargo or runtime dependency on `decapod`). `memoria-ai` (`DecapodLabs/memoria`) remains a sibling CLI consumer that delegates governance to `decapod` via process invocation without any Cargo dependency on `decapod`, preserving a strictly acyclic dependency graph.
- **Side-effect-free version & capability advertisement (`src/decapod/core/memoria_cli.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**:
  - `memoria_cli::{embedded_memoria_core_version, static_embedded_memoria_info, runtime_embedded_memoria_info, probe_standalone_memoria_bin, build_system_version_json}` derive compiled engine metadata directly from `memoria_core::engine::core_info()` and probe `DECAPOD_MEMORIA_BIN` / `MEMORIA_BIN` / `PATH` without spawning child processes or touching `.decapod/`.
  - `static_capabilities()` keeps `CapabilitiesReport` deterministic (`standalone_cli_available: false`), while `generate_capabilities()` layers live host availability onto `CapabilitiesReport.memoria`.
- **Dual-mode embedded `decapod memoria` execution & fail-closed handoff (`src/decapod/core/memoria_cli.rs`, `src/decapod/cli.rs`)**:
  - Non-initializing discovery commands (`version`, `discover`, `schema`) bypass repository and session initialization so they succeed anywhere (including inside Darkmatter bundles with an empty `PATH`).
  - Default store operations (`init`, `status`, `remember`, `recall`, `search`) target repository-owned `.decapod/memoria/` via `RepoMemoriaStore` (activating fresh generation-0 stores atomically via `activate_fresh_repo_memoria`), while `--store <PATH>` / `MEMORIA_STORE` operates directly on external Git-native Memoria repositories via `MemoriaEngine::{open, status, capture, rank, search}` with mandatory v2 14-field `ValidatedClassification`, UTF-8-safe 240-byte datagram preview + SHA-256-verified `AuxiliaryRecord::with_long_body` overflow, disjoint pending-ref capture followed by atomic `git update-ref <branch> <commit> <base>` CAS advancement, and `MEMORIA_NESTED_GIT_FORBIDDEN` refusal for paths inside `.decapod/`.
  - `decapod memoria exec -- <ARGS...>` routes through `MemoriaCliAdapter::resolve_and_verify` inside Git repositories (strictly rejecting checkout-supplied binaries with `MEMORIA_CLI_UNTRUSTED_BINARY` and verifying `memoria discover` v2 / 256-byte wire contract) or `verify_standalone_bin_outside_repo` outside repositories.

## Cross-Repo Release Cascade v2 Step-2 Live Activation Architecture (`cicd_01matfabfjfjktah`)

- **Live `.github/workflows/` materialization against `v0.204.1` compiled digests (`.github/workflows/emit-release-cascade.yml`, `.github/workflows/cascade-upgrade.yml`)**: Activates both hardened v2 workflow files byte-for-byte from `tests/fixtures/` so `SourceInventory::validate_cascade_workflows()` in `v0.204.1` (`src/decapod/core/readiness_profile.rs`) admits both workflows at their exact compiled SHA-256 digests (`402ef104...` and `4c1d9b62...`) with zero changes to `.github/workflows/release.yml`, `.github/workflows/ci.yml`, `decapod.pr-readiness.v1` PR obligations, or exclusions.
- **Explicit 12-workflow inventory & live fixture parity (`tests/source_ci_profile_policy.rs`, `assets/tools/test_cascade_upgrade_deps.py`, `.decapod/config.toml`)**: Registers `emit-release-cascade.yml` and `cascade-upgrade.yml` in `any_new_workflow_requires_explicit_inventory_review` and `finite_inventory_exactly_covers_pr_jobs_and_explicitly_excludes_other_jobs` (proving zero `pull_request:` triggers), enforces live-vs-fixture byte identity and exact `v0.204.1` SHA-256 digests in `test_live_v2_cascade_workflows_match_reviewed_digests_and_fixtures`, and reconciles `.decapod/config.toml` `reviewed_sources_digest`.

## Safe Remote Control-Ref Sync, Single-Snapshot Fleet Readiness & `DecapodLabs/decapod` Sidecar Cutover (#2736)

- **Remote-tracking staged `fetch_control_refs` (`src/decapod/core/sidecar_state.rs::fetch_control_refs`, `fetch_control_refs_for_read`, `is_network_remote_url`, `is_commit_ancestor`)**:
  - Fetches remote control namespaces (`meta/*`, `frontier/*`, `leases/*`, `resources/*`, `policy/*`, `governance/*`, `presence/*`) into `refs/remotes/<remote>/decapod/*` first and applies local updates atomically via `git update-ref --stdin` rather than running `git fetch --prune` directly into `refs/decapod/*`.
  - Durable monotonic namespaces (`meta/*`, `frontier/*`, `policy/*`, `governance/*`, `presence/*`) are never pruned by remote fetch, and `refs/decapod/frontier/active` refuses to rewind when local HEAD is strictly ahead of a stale remote ancestor (`merge-base --is-ancestor`). Ephemeral lock refs (`leases/*`, `resources/*`) are pruned locally only when the remote advertises `frontier/active`, preventing an empty or manifest-only partial remote from wiping local tasks or leases.
  - Coalesces read-path remote fetches (`fetch_control_refs_for_read`) within a bounded `2s` in-process window on network remotes (`https://`, `http://`, `ssh://`, `git@`) while keeping local bare remotes and all CAS write/retry paths immediately uncached.
- **Single-snapshot sidecar fleet evaluation (`src/decapod/core/sidecar_state.rs::load_active_frontier_snapshot`, `src/decapod/core/todo_state.rs::dependency_readiness_from_frontier`, `fleet_health_state`)**:
  - Loads `ActiveFrontierState` and lease-overlaid active tasks from one coherent snapshot (`load_active_frontier_snapshot`) and evaluates every claim's dependency readiness purely in-memory (`dependency_readiness_from_frontier`), eliminating the O(N) per-claim remote SSH `git fetch` storm previously triggered by `decapod todo fleet` over remote-backed sidecars.
- **Explicit repository sidecar declaration (`.decapod/config.toml`)**: Pins `[state] backend = "sidecar"`, `suffix = ".decapod"`, `remote_provisioning = "manual"`, `private_only = true`, and `sync_interval_secs = 30` alongside `[repo].backend = "local"` on `DecapodLabs/decapod` while preserving existing repository configuration sections intact.

## Cross-Repo Release Cascade v2 Step-1 Admission & `dactyl -

> memoria -> decapod` Lockstep Architecture (`cicd_01marb4dgcjf7754`)

- **Diamond-safe `memoria-core`-driven dependency resolution (`assets/tools/cascade-upgrade-deps.py`, `assets/tools/test_cascade_upgrade_deps.py`)**: Replaces independent `dactyl-db`/`memoria-core` max-version resolution with a strict lockstep graph (`dactyl -> memoria -> decapod`) where `DecapodLabs/memoria` (`memoria-core`) is the canonical driver, `dactyl-db` is derived solely from `memoria-core`'s crates.io normal `=X.Y.Z` dependency metadata and independently verified against `crates.io` (non-yanked) and `DecapodLabs/dactyl` GitHub Releases (`v{D}`), and `--apply` atomically synchronizes `Cargo.toml`, `Cargo.lock`, `tests/release_dependency_policy.rs`, optional `MODULE.bazel.lock` (`--update-bazel-lock`), and the bounded `<!-- decapod-upstream-pins:start/end -->` living-spec block in `.decapod/managed/specs/INTERFACES.md` with full rollback on error.
- **Governed two-step v2 workflow admission (`src/decapod/core/readiness_profile.rs`, `src/decapod/core/readiness_profile/tests.rs`, `tests/fixtures/{emit-release-cascade,cascade-upgrade}.yml`)**: Keeps `.github/workflows/` unchanged on `v0.204.0` (avoiding `CONTROLLER_CONTRACT_UNSUPPORTED` against the released `v0.204.0` controller while preventing premature activation of v1 workflows) and updates the staged v2 fixtures and compiled `EMIT_RELEASE_CASCADE_WORKFLOW_DIGEST` (`402ef104...`, per-target App token minting) and `CASCADE_UPGRADE_WORKFLOW_DIGEST` (`4c1d9b62...`, `fix(deps):`, Bazelisk `v1.26.0`, pinned `decapod` governance/specs/digest reconciliation, GraphQL `createCommitOnBranch` signed commit) so `v0.204.1` admits immediate byte-for-byte Step-2 activation without altering any PR obligations or exclusions.

## Canonical `[repo].backend = "local"` Memoria Sidecar Convergence & Legacy Detection Architecture (#2725, #2722)

- **Converged logical vs. physical backend model (`src/decapod/cli.rs::BackendType`, `src/decapod/core/state_backend.rs::StateBackendKind`, `src/decapod/core/state_runtime.rs`)**:
  - `BackendType` exposes three canonical variants: `Local` (`"local"`, serde/clap aliases `"state"`, `"sidecar"`), `Cloud` (`"darkmatter"`, alias `"cloud"`), and `Sqlite` (`"sqlite"`). `StateBackendKind::from_repo_backend` maps `Local -> Sidecar`, `Sqlite -> Sqlite`, and `Cloud -> Cloud`.
  - `state_runtime::effective_state_backend_for_project` separates logical config from physical runtime dispatch via bounded project-root resolution (`find_bounded_decapod_project_root`, never crossing `.git` boundaries or matching unrelated ancestor `.decapod/` directories):
    1. Accepted or local `Cloud` fails closed to `StateBackendKind::Cloud`.
    2. Explicit `[repo].backend = "sqlite"` or `[state].backend = "sqlite"` resolves to `StateBackendKind::Sqlite` (while blocking candidate-worktree downgrades from accepted `Sidecar` bases).
    3. Explicit `[state].backend = "sidecar"`, `.decapod/data/migration_receipt.json`, or an initialized `<parent>/<project>.decapod` Git repository resolves to `StateBackendKind::Sidecar`.
    4. Existing pre-migration `.decapod/data/decapod.db` on project or main root without sidecar signals stays safely in `StateBackendKind::Sqlite` compatibility mode until `decapod state migrate`.
    5. Initialized repositories with `.decapod/config.toml` and no legacy `decapod.db` resolve to `StateBackendKind::Sidecar` with zero `decapod.db` creation; uninitialized bare directories default to `Sqlite` for low-level storage fixtures.
  - `DbBroker::{effective_state_backend, is_cloud, is_state, is_sqlite}` and `BackendSelection::route` delegate directly to this single source of truth; SQLite-initialization guards across `lib.rs`, `assurance.rs`, `todo.rs`, `db_maintenance.rs`, and `validate.rs` gate strictly on `is_sqlite` rather than `BackendType::Local`.
- **Lift-and-shift ETL retirement & parity architecture (`src/decapod/core/state_migrate.rs`, `src/decapod/core/workunit.rs`, `src/decapod/core/trace.rs`, `src/decapod/core/todo_state.rs`, `src/decapod/core/governance_document/scope_reconciliation.rs`, `src/decapod/plan_governance.rs`, `src/decapod/plugins/policy.rs`)**:
  - `migrate_sqlite_to_sidecar` drops the SQLite connection before post-verification retirement, verifies parity with `HostWitnessStore::open_isolated`, writes `[repo].backend = "local"` + `[state].backend = "sidecar"` atomically via `set_project_config_backend`, re-verifies `.decapod/data/decapod.db.pre-v1-backup` SHA-256, and removes retired `.decapod/data/decapod.db` (`-wal`/`-shm`) via `retire_active_sqlite_db`. `rollback_migration` verifies backup SHA-256, restores `decapod.db`, and writes `[repo].backend = "sqlite"` + `[state].backend = "sqlite"`.
  - Harvested sidecar parity paths persist traces to locked `.decapod/data/state-traces.jsonl`, store `workunit` journals in Plane 2 `ControlPlane` (`AuditDatasetLog` stream `events::WORKUNIT`), resolve plan-execution todo readiness via `todo::get_task`, skip `todo_db_path().exists()` in `reconcile_scope_projections`, and enforce `enforce_broker_mutation_policy[_for_target]` in `todo_state::archive_task_state` and `plugins/policy.rs::run_policy_cli_as`.

## Sidecar prerequisite observations (#2479)

Refresh the configured control refs once per work claim. Resolve the active task and its prerequisite nodes and edges in the same loaded frontier. Overlay the live lease using the existing lease reader. Lease refs, comments and completion receipts remain separate records and this observation grants no execution authority.

## Explicit prerequisite disposition (#2479)

The fleet projection and its readiness predicate share one direct blocker check. Normalize proof references and eliminate only identical observations. Keep conflicting rows for the same identifier so an earlier passing record cannot erase a blocker. Evaluate cycles independently.

## Cross-Repo Release Cascade Step-1 Admission, Downstream Auto-Updater & Workflow Fixtures (`data_01maqan6xdej0s4c`)

- **Two-step finite workflow admission (`src/decapod/core/readiness_profile.rs`, `src/decapod/core/init_reconciliation/mod.rs`, `src/decapod/core/readiness_profile/tests.rs`)**: Because `decapod.pr-readiness.v1` evaluates `.github/workflows/*` against the active controller's compiled allowlist, Step 1 leaves `.github/workflows/*` byte-unchanged on `origin/master` while adding `EMIT_RELEASE_CASCADE_WORKFLOW_PATH`, `CASCADE_UPGRADE_WORKFLOW_PATH`, exact compiled SHA-256 constants (`EMIT_RELEASE_CASCADE_WORKFLOW_DIGEST`, `CASCADE_UPGRADE_WORKFLOW_DIGEST`), and `SourceInventory::validate_cascade_workflows()` (mirroring `RELEASE_IMAGES_WORKFLOW_PATH`). Both workflows remain optional when absent (Step 1) and admitted strictly at their exact reviewed SHA-256 digests when present (Step 2), rejecting tampered bytes (`ControllerContractUnsupported`) and unknown sibling workflows (`UnsupportedSource`) while preserving all PR obligations and exclusions unchanged.
- **Cryptographically pinned Step-2 workflow fixtures (`tests/fixtures/emit-release-cascade.yml`, `tests/fixtures/cascade-upgrade.yml`)**: Stores the exact Step-2 non-PR workflow payloads outside `.github/workflows/` so `readiness_profile::tests::reviewed_cascade_workflows_admitted_only_at_exact_digests_without_changing_pr_obligations` and `assets/tools/test_cascade_upgrade_deps.py` verify byte-for-byte SHA-256 parity, YAML syntax, zero `pull_request` triggers, `github.repository == 'DecapodLabs/decapod'` guards, and `env:`-only expression binding without modifying `.github/workflows/release.yml` or breaking `v0.203.3` validation.
- **Zero-trust stdlib Python upgrader with atomic rollback (`assets/tools/cascade-upgrade-deps.py`, `assets/tools/test_cascade_upgrade_deps.py`)**: Uses Python 3.9+ stdlib only (`LiveUpstreamResolver` + offline `FixtureUpstreamResolver`), ignores external dispatch payloads, verifies GitHub Releases + `crates.io` parity for `dactyl-db` (`DecapodLabs/dactyl`) and `memoria-core` + `memoria-ai` (`DecapodLabs/memoria`), enforces monotonic semver (`EXIT_DOWNGRADE_REFUSED = 4`) and completeness (`EXIT_WAITING_ON_UPSTREAM = 3`), and on `--apply` atomically updates `Cargo.toml` (`[dependencies]` exact `=X.Y.Z` pins preserving `dactyl-db` features `["sqlite", "neon"]`), runs `cargo update -p dactyl-db -p memoria-core`, verifies exact single-entry `crates.io` registry `Cargo.lock` 64-hex SHA-256 checksums, and rewrites the scoped test assertions inside `tests/release_dependency_policy.rs::{dactyl_release_uses_registry_version_and_matching_lockfile, memoria_core_release_uses_registry_version_and_matching_lockfile}` with full rollback on error.

## Darkmatter Pro CLI Funnel & Onboarding Boundary Architecture

- **Single-source enrollment URL construction (`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_zero_setup_onboarding.rs`, `src/decapod/lib.rs`)**:
  - Centralizes purchase-first CLI enrollment parameters (`intent=onboard&purchase_contract=darkmatter_pro&source=cli`) in `cloud_client::{CLOUD_PRICING_URL, CLOUD_SIGNUP_URL, pricing_enrollment_url, signup_enrollment_url}` while isolating MFA/destination routing in `CLOUD_DARKMATTER_URL` / `darkmatter_destination_url`.
  - Both `cloud_zero_setup_onboarding::minimal_darkmatter_signin_url` and interactive onboarding cards in `src/decapod/lib.rs` compose on `cloud_client::{pricing_enrollment_url, signup_enrollment_url, encode_rfc3986}` rather than concatenating raw `?repo=` strings or legacy `/auth/github` paths, guaranteeing single-`?` query structure, safe RFC 3986 parameter encoding, and zero server-pricing duplication in the Rust CLI.
- **Non-admin CTA suppression & test coverage (`src/decapod/core/cloud_project.rs`, `tests/unit/core/cloud_project_tests.rs`, `tests/cloud_zero_setup_onboarding_1896.rs`, `tests/common/cloud_managed_scenarios.rs`, `tests/cloud_admin_boundary.rs`)**:
  - `cloud_project::enrich_diagnostic` matches both `"Darkmatter Settings ->"` and `"Darkmatter Admin ->"` alongside `enrollment_url` when `admin_contact_required == Some(true)` so non-admin contributors continue receiving org-admin contact instructions rather than purchase/binding CTAs.
  - Unit and integration suites verify canonical purchase-first URL generation, negative controls against `/auth/github`, `/pricing`, `/signup`, `/admin`, stale `"Darkmatter Admin"` labels, and hardcoded `$` price strings, while keeping free local (`backend = "local"`) and sidecar (`backend = "state"`) defaults zero-egress and account-free.

## CLI Version Entrypoint, Local Container Candidate Custody & Shell Exit Propagation (#2702, #2706)

- **Early-return CLI version dispatch (`src/decapod/cli.rs::Cli`, `Command::Version`, `src/decapod/lib.rs::run`)**: Removes `disable_version_flag = true` on `Cli` so clap handles `--version` and `-V` at parse time with zero filesystem or session side effects, and adds top-level `Command::Version` handled in `run()`'s pre-session match before repository discovery, migrations, or store initialization (`tests/cli_version_2702.rs`, `tests/gatling.rs`).
- **Retained-worktree canonical root resolution & host-attested container candidate custody (`src/decapod/plugins/container.rs::resolve_repo_path_from`, `run_container`; `src/decapod/core/authoring.rs::ContainerCandidateCustody`, `verify_host_live_claim_for_candidate`, `load_and_verify_container_candidate_custody`, `check_authoring`, `state_check_authoring`)**: Resolves `workspace::get_main_repo_root` when `--repo` is omitted so `policy_view::prepare` mounts at the canonical host `.git` without `CANONICAL_POLICY_MISSING`. For `--candidate`, verifies the live exclusive task claim and matching binding on the host before container launch and writes `decapod-container-candidate.json` inside the read-only `policy_view/.git` mount; inside the container (`is_in_container_runtime()`), `check_authoring` and `state_check_authoring` verify exact workspace path, canonical repository ID, actor, branch, `HEAD` SHA, base commit, and live lease/binding state while keeping unattested or host-side standalone clones fail-closed (`tests/local_container_candidate_recovery_2706.rs`).
- **Pre-checkpoint command status propagation (`src/decapod/plugins/container.rs::build_container_script`)**: Captures `__decapod_cmd_status=$?` immediately after `user_cmd` and exits with `$__decapod_cmd_status` whenever nonzero, preventing POSIX `set -e` AND-list (`cmd1 && cmd2`) fallthrough into checkpoint, commit, or host-control-plane post-processing (`tests/unit/plugins/container_tests.rs`).

## Direct Local-Operator Database Recovery & Governed Same-Parent Archive Architecture (#2720)

- **Fail-closed local-operator eligibility gate (`src/decapod/core/db_maintenance.rs::check_direct_local_operator_context`, `record_direct_local_operator_audit`)**: Evaluates canonical policy via `resolve_canonical_policy(invocation_dir)` and admits direct local-operator dispatch only when `DECAPOD_AGENT_ID` is unset/empty, `policy.backend == BackendType::Local`, `policy.unmerged_branch_violation.is_none()`, `!policy.canonical_revision.ends_with(":accepted-ref")`, `policy.workspace_root == policy.main_root` (not inside `.decapod/workspaces/*` or a linked worktree), and `workspace::get_workspace_status(&policy.main_root)` confirms `is_main_repo && !in_worktree && is_protected`. Every local-operator execution writes a redacted `DbMaintenanceAuditRecord` (`agent_id = "local-operator"`, `worktree_id = "canonical-main-root"`, `implies_validation_ready = false`).
- **Pre-migration CLI dispatch (`src/decapod/lib.rs::should_dispatch_governed_database_cli`, `run_direct_local_operator_database_cli`, `resolve_direct_operator_path`)**: Dispatches eligible top-level `DatabaseCommand::{Verify,Backup,Recover}` before startup migrations, presence clock-in, and protected-branch agent guards, resolving relative paths against canonicalized `invocation_dir` so relative `.decapod/data/<archive>.db` arguments match `policy.main_store_root` without masking symlinked absolute paths.
- **Same-parent governed archive confinement (`src/decapod/core/db_maintenance.rs::validate_agent_recovery_archive_destination`, `run_maintain_recover`)**: Defaults governed `db.recover` archives to `.decapod/data/pre_recover_<ulid>.db`, enforces `canonical_parent == canonical_store` (rejecting `.decapod/backups/` with `RECOVERY_ARCHIVE_OUTSIDE_DATA_DIR`), blocks `..` traversal, symlinks, hidden/sidecar extensions, active Decapod datastore names (`decapod.db`, `todo.db`, `witnesses.db`, `automation.db`, `governance.db`, `memory.db`, `broker.dedupe.db`), and existing target/sidecar paths before calling `DactylBridge::recover_from_dump_reload`.

## Read-Only Onboarding Inspection & Embedded Product Field Guide Separation (`#2710`)

- **Pre-migration, zero-write, zero-egress onboarding dispatch (`src/decapod/core/onboarding.rs`, `src/decapod/lib.rs`, `src/decapod/cli.rs`)**:
  - Routes `Command::Onboarding(OnboardingCli)` in `lib.rs::run` alongside `Command::Eval`, `Command::Analyze`, and `Command::Discover` before startup migrations, `.decapod/` resolution, storage locks, session acquisition, or worktree enforcement, executing under `OperationClass::AnalyzeReadOnly` with `read_only = true`, `mutations_performed = 0`, and `network_probes_performed = 0`.
  - Resolves exact Git root via read-only `git --no-optional-locks -c core.hooksPath=/dev/null -c core.fsmonitor=false rev-parse --show-toplevel` (`GIT_OPTIONAL_LOCKS=0`, `GIT_TERMINAL_PROMPT=0`, `GIT_NO_LAZY_FETCH=1`), inspects `.decapod/` presence to distinguish `OnboardingState::InitializedResume` from `OnboardingState::UninitializedBootstrap` (`should_reinitialize = false`), parses active backend read-only via `DecapodProjectConfig::load` without creating files, and scans standard instruction files (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `.cursorrules`, `.github/copilot-instructions.md`) with a bounded 64 KiB read cap to distinguish Decapod-managed entrypoints from custom project instructions requiring preservation.
- **Strict separation between embedded Product Field Guide and Governance Constitution (`docs/agent/product-field-guide.md`, `assets/build/compress_constitution.rs`, `.config/build/decapod.BUILD.bzl`)**:
  - `assets/build/compress_constitution.rs` embeds `docs/agent/product-field-guide.md` under the `docs/agent/` namespace alongside the rest of the agent orientation corpus (explicitly declared in `.config/build/decapod.BUILD.bzl`'s `build_script` `data` inputs), leaving `assets/constitution.json` untouched and keeping `decapod constitution list` strictly free of product field guide content.

## Observed Failure Regression Fixture & Exact-Subject Evaluation Architecture (`src/decapod/plugins/eval.rs`, #2696)

- **Session-native, zero-new-service extension of existing evaluation kernel (`src/decapod/plugins/eval.rs`)**: Extends Decapod's existing `qa eval` artifact model (`EvalPlan`, `EvalRun`, `EvalAggregate`, `RequiredEvalCase`) additively with backwards-compatible optional fields (`schema_version` `"2.1.0"` when extended fields are present; `"1.0.0"` / `"2.0.0"` hashes preserved byte-for-byte when omitted) while reusing existing `core/interop/portable_observation.rs`, `core/fleet_workforce.rs`, `core/governed_transition.rs`, `core/agent_eval.rs`, and `core/causal_graph.rs` with zero new daemons, schedulers, collectors, prompt CMSes, or slash commands.
- **Proposal-only scenario compilation & weakness inspection (`propose_regression_scenario_fixture`, `inspect_fixture_test_weakness`, `verify_scenario_fixture_proposal`, `proposal_to_required_eval_cases`)**: Enforces hard size/cardinality caps (`64 KiB` serialized ceiling, `<= 32` cases/mocks/checks, `<= 2 KiB` and `<= 12` lines per text field), scans all fields through `trace::redact_string`, `db_maintenance::redact_secrets`, `trust_egress::scan_for_credential_leaks`, and explicit raw-transcript / hidden-reasoning / private-source detectors, inspects deterministic checks for self-serving agent assertions or missing observable effects, and emits purely proposal-only artifacts with zero disk mutation until admitted through existing governance into `RequiredEvalCase` specifications.
- **Case partitions, execution mode separation & advisory sensitivity (`EvalCasePartition`, `EvalExecutionMode`, `ExternalStateMode`, `AdvisoryModelJudgment`, `AdvisoryGraderSensitivitySummary`, `ExecutionModeSummary`)**: Freezes `regression`, `adversarial`, and `holdout` (`holdout_frozen_digest` mandatory with `independent_criterion = true`) partitions plus `policy_hash`, `compiler_hash`, `test_suite_hash`, and `require_failing_baseline` into `EvalPlan.plan_hash`; separates offline mocked replay from live reruns, repeated runs, and unknown external state; attaches versioned advisory model judgments strictly to exact `observation_digest` without altering primary verdicts or independent proof; and evaluates exact `(repo, baseline_revision, candidate_revision, baseline_subject_digest, candidate_subject_digest)` regression proof fail-closed via `verify_regression_fixture_proof`, emitting compact typed evidence suitable for `causal_graph::ingest_external_observation` (`grants_readiness = false`).
- **Deterministic failure-family investigation index & occurrence preservation (`normalize_failure_signature`, `group_failure_families`, `verify_failure_family_index`, `failure_observation_from_{eval_run,portable_observation,incident_bundle}`)**: Pure, side-effect-free grouping inside `src/decapod/plugins/eval.rs` (capped at `MAX_FAILURE_OBSERVATIONS = 256` and `MAX_FAMILY_SOURCE_REFS = 64`) reusing existing `EvalRun`/`EvalPlan`, `ImportedPortableObservation`, `IncidentRootCauseBundle`, and `MemoriaRecall` advisory sources without introducing any clustering service or raw transcript store; normalizes volatile message tokens under versioned normalizers (`sig-norm.v1`/`sig-norm.v2`), deduplicates strictly on non-conflicting stable `delivery_identity` + identical canonical `event_payload_digest`, surfaces `FailureIdentityConflict` without last-write-wins, preserves missing-identity observations distinctly with `distinct_attempt_count_exact = false`, preserves `ClassificationRevisionEntry` audit trails, detects `RecurredAfterQualifiedRepair` against independently verified `QualifiedRepairRecord`s, and refuses closure from unrelated successful `RelatedCallObservation`s.

## Detached Cryptographic Admission Receipt Verification Architecture

- **Pure offline verification kernel (`src/decapod/core/admission_receipt.rs`, `src/decapod/core/crypto_agility.rs`)**:
  - Reuses existing `ring` (`ED25519`, `ECDSA_P256_SHA256_ASN1`, `ECDSA_P256_SHA256_FIXED`), `sha2` (`Sha256`), and `crypto_agility` (`CryptoAgilityDescriptor`, `SignatureAlgorithm::HybridEcdsaP256MlDsa65`, `PqSignatureBackend`) with zero new crate dependencies and zero custom cryptographic primitives.
  - Canonicalizes `AdmissionReceiptPayload` into a `BTreeMap`-ordered compact JSON byte string (`canonical_payload_bytes`) hashed with `Sha256` and signed under the explicit domain separator `decapod.admission-receipt.v1\n`.
  - Verifies raw base64 and RFC 8410 / RFC 5480 SPKI DER public keys by checking `sha256(public_key_bytes)` against both `trust_root.public_key_fingerprint` and `envelope.public_key_fingerprint`, enforces `lifecycle_state == "active"`, exact `key_id`/`key_epoch`/`active_epoch`/`min_accepted_epoch`/`sig_alg` continuity, fail-closed hybrid PQ verification when a hybrid `sig_alg` is declared, non-empty canonical `sha256:<64hex>` evidence digests, bounded validity windows, and byte-for-byte `ExpectedAdmissionCandidate` binding.
  - Computes `compute_release_fingerprints_digest` over sorted `ENTRYPOINT_FILES` without changing any entrypoint format, and stores detached receipts outside the checkout at `.decapod/data/admission-receipts/<commit>.json` via atomic `0600` writes so worktrees stay clean and commit OIDs remain acyclic.
- **Runtime assurance identity, manifest provenance & hosted validation enforcement (`src/decapod/core/enterprise_auth.rs`, `src/decapod/core/project_specs.rs`, `src/decapod/core/cloud_proof.rs`, `src/decapod/core/validation_runtime.rs`)**:
  - Extends `EffectiveConfigV1` and `RemoteEffectivePolicySnapshot` with optional `assurance: Option<EffectiveAssuranceConfig>` (omitted when `None` or in local/state modes) and extends `ProjectSpecsManifest` with optional `assurance_key_id`, `assurance_key_epoch`, and `assurance_public_key_fingerprint` while retaining `schema_version = "1.1.0"`.
  - Adds `ADMISSION_RECEIPT_ISSUE_OP` / `ADMISSION_RECEIPT_GET_OP` helpers on `ProofControlTransport` and `DactylProofControlTransport`, and integrates `verify_darkmatter_admission_for_candidate` into `validation_runtime::run` so accepted darkmatter repos fail closed on `revoked` (`ADMISSION_KEY_REVOKED`) or `suspended` (`ADMISSION_KEY_SUSPENDED`), auto-fetch/cache/verify detached receipts on `protected` (honoring `DECAPOD_ADMISSION_RECEIPT_PATH`), and leave `local`, `state`, and `not_configured` paths completely unchanged.
- **Offline CLI & forge-agnostic remote identity (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/repo_identity.rs`)**:
  - Wires `decapod verify-admission` as a sessionless, worktree-free, zero-network CLI command returning exit code `0` + JSON verdict on valid admission or exit code `1` + typed `ADMISSION_*` error code on any failure.
  - Extends `repo_identity::resolve_repository_identity_from_remote` additively via `parse_forge_agnostic_remote` and `RepositoryIdentity::remote_identity_digest` to normalize GitLab, Forgejo, Gitea, and self-hosted HTTPS/SSH origins while preserving `parse_github_repository` behavior verbatim.

## Verification Mutation Campaign, Holdout Replay, Cryptographic Conformance & Editorial/Brand Architecture (#2703, #2704)

- **Authoritative Rust conformance suites (`tests/crypto_reference_vectors_2703.rs`, `tests/verification_contracts_2703.rs`)**:
  - Directly exercise public library seams (`core::crypto_agility::sha3_256`, `HybridCustodyEnvelope`, `core::cloud_dpop::{PublicEd25519Jwk, DeviceKeyMaterial, verify_dpop_request_proof}`, `core::http_transport::verify_bearer_token`, `core::entrypoint_integrity::{validate_entrypoint, refresh_entrypoint_metadata}`, `core::workspace::verify_validation_artifacts_for_publish`, `core::action_admission::require_causal_execution_witness`, `core::project_specs::verify_spec_materiality_or_reviewed_attestation`, and `core::deterministic_verification::evaluate_verification_applicability`) without duplicating production verifiers or introducing host disk-reserve coupling.
- **Isolated frozen-fixture mutation & replay harness (`tests/verification_qualification_2703/{contracts.v1.json,run_campaign.py,replay_holdout.py,run_workflow_classes.py}`)**:
  - Copies the repository into an isolated disposable temp directory with a separate disposable `CARGO_TARGET_DIR` (seeded via APFS copy-on-write on macOS without mutating `repo_root/target` and cleaned up on exit), runs clean pre/post baselines before and after every batch, classifies strictly under the 7-state taxonomy (`killed | survived | invalid | equivalent | timeout | not_run | indeterminate`), separates `synthetic_bad_implementation`, `verifier_quality_control`, and `known_good_irrelevant_change` buckets so the explicit denominator (`detected / executed_valid_determinate_non_equivalent`) is never inflated, and verifies independent holdout replay agreement against the frozen `frozen_holdout` split.
  - `run_workflow_classes.py` executes the built `target/debug/decapod` binary on fresh disposable Git repositories across 5 recurring engineering workflow classes (`incremental_spec_reconciliation`, `terse_completion_intent`, `blocked_proof_custody_recovery`, `fresh_agent_continuation`, `concurrent_self_hosting_pr_readiness`), recording both governed candidate and isolated unguarded control observations into `docs/conformance/empirical-assurance-2704.v1.json`.
- **Embedded constitution & public surface brand alignment (`assets/constitution.json`, `docs/book/theme/index.hbs`, `docs/book/src/custom.css`, `README.md`, `docs/book/src/{index,introduction,quickstart}.md`, `assets/showcase/generated/*`)**:
  - Reconciles editorial doctrine and the mandatory brand invariant into existing nodes (`methodology/PRODUCT`, `docs/README`, `core/DOCS`) and bounded `lookup` terms (`<= 12` entries each) while preserving the exact 241-node graph, `assets/build/constitution_admission.rs` binding boundaries, and `assets/schemas/constitution.schema.json` constraints; aligns mdBook header light/dark wordmarks (`logo-a.png` / `logo-b.png` with `.logo-b` CSS selectors) and synced README showcase media.

## Public Marketplace, Plugin SDK, Continuation Replay, Capability Discovery & Per-Repo Machine Architecture (#2764, #2765, #2768, #2769, #2775, #2782)

- **Multi-stage extension admission & inert continuation (`src/decapod/core/extension_sdk.rs`, `src/decapod/core/plugin_sdk.rs`)**:
  - `AdmissionStage::{AuthorLint, Conformance, RuntimeAdmission}` separates author lint (`lint_extension_manifest`), adversarial conformance (`verify_extension_manifest`), offline simulation (`simulate_extension`), immutable multi-target packaging (`package_extension_release`), and dual-root runtime admission (`marketplace::admit` / `marketplace::admit_with_pins` emitting `MarketplaceAdmissionDecision` under `decapod.marketplace-admission.v1`).
  - `ExtensionCarrier::validate_target_compatibility` cross-checks `wasm32-wasip2` vs native OS/arch triples; `marketplace::AdmissionPolicy` enforces host API versions, execution-mode and egress ceilings, revocation sets, monotonic `policy_epoch`, and account binding while `marketplace::verify`/`admit` fail closed (`MARKET_ROOTS_UNPROVISIONED`) when production trust roots are absent.
  - `ContinuationObservation` (`decapod.continuation-observation.v1`), `ContinuationProposal` (`decapod.continuation-proposal.v1`), `validate_continuation_observe_delta_exchange`, and `evaluate_continuation_observation` operate strictly inside `observe_delta` of `decapod.plugin.rpc.v1` without altering `PluginRpcRequest`/`PluginRpcResponse` `#[serde(deny_unknown_fields)]` or `ALLOWED_PLUGIN_RPC_METHODS`, enforcing `grants_readiness = false`, `side_effects_performed = 0`, exact attempt matching, and inert replay across duplicates, gaps, reorderings, input changes, stale generations, cancellations, expired cursors, and conflicts.
- **Outside-repo Marketplace installer (`src/decapod/core/marketplace.rs`)**:
  - `MarketplaceClient` resolves storage strictly outside source repos and `<project>.decapod` sidecars via `validate_store_outside_repo_and_sidecar`, uses bounded loopback TCP (`TcpStream`) or HTTPS-only `curl --disable` transport (zero redirects), stages non-executable artifacts (`0600`), verifies exact length + SHA-256 + `admit_with_pins` before atomic promotion, enforces monotonic `policy_epoch`/`listing_revision` and single-use challenges in `policy_state.json`, preserves prior admissible versions on update failure, and writes append-only `OfflineInstallReceipt` files replayable offline via `replay_offline_receipt_in_store` after `remove`.
- **Bounded optional capability hints (`src/decapod/core/optional_capabilities.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/capability_contract.rs`, `src/decapod/core/discover.rs`)**:
  - `evaluate_optional_capabilities` enforces `HARD_MAX_OPTIONAL_HINTS = 5`, strips ANSI/bidi/control sequences and secrets (`sanitize_untrusted_text`, `sanitize_listing_url`), applies project (`.decapod/config.toml` `[capabilities]`) and user (`<marketplace_home>/dismissals.json`) dismissals, suppresses in CI/headless, degrades honestly offline, and is checked by `capability_contract::validate_optional_hints_non_authoritative`.
- **Shared host identity, sidecar machine refs & offline Ed25519 leases (`src/decapod/core/host_identity.rs`, `src/decapod/core/broker.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/machine_lease.rs`)**:
  - `core::host_identity::os_current_host_id` is shared by `core::broker` and `resolve_host_identity` (deriving domain-separated SHA-256 `machine_id` with `0600` persisted local fallback for containers).
  - `SidecarStateRepo` writes disjoint `refs/decapod/machines/<machine_id>:machine.json` descriptors debounced via `<project>.decapod/.local/machine-heartbeat.json`, fetches them non-destructively via `sync_machine_refs`, and retires slots monotonically via `retire_machine`.
  - `core::machine_lease::evaluate_machine_authorization` enforces 8-field `MachineAuthRequest`, verifies Ed25519 `SignedMachineLease` cached at `<project>.decapod/.local/lease.json` and optional `SignedSiteLicenseBundle`, returns neutral `slot_limit_reached` with endpoint-supplied `action_url`, and unconditionally allows `ReadOnlyCiValidation` and `OfflineReceiptReplay`.

## Headless Onboarding Gate & Docs Manifest Parity Architecture (#2700, #2672)

- **Headless onboarding guard (`src/decapod/onboarding.rs::interactive`, `interactive_with_state`)**: Routes terminal interactivity checks through `interactive_with_state(base_init, proof, crate::core::headless::is_headless(), io::stdin().is_terminal(), io::stdout().is_terminal())` so both `--headless` and truthy `DECAPOD_HEADLESS` short-circuit interactive onboarding even when attached to a real PTY/TTY.
- **Deterministic docs parity enforcement (`tests/docs_manifest_parity.rs`)**: Parses `docs/docs.json` and `docs/book/src/SUMMARY.md` and traverses `docs/book/src/**/*.md` (excluding `SUMMARY.md`) to enforce exact 1:1 chapter parity, unique slugs/files, and zero missing or orphaned book pages.
- **Provider-independent extension & observation boundary documentation (`docs/book/src/reference/extensions.md`)**: Documents the shipped `decapod ext verify` (`decapod.extension-manifest.v1`, `wasm32-wasip2` / scrubbed stdio JSON-RPC `decapod.plugin.rpc.v1`, `grants_readiness: false`, default-deny HTTPS egress) and `decapod observe ingest` (zero-egress local ingestion, SQLite `CHECK(grants_readiness = 0)`) boundary for external knowledge providers such as Exa with zero new core dependencies.

## Permanent Multi-Channel Release Convergence & Consumer CI Integrity Architecture (#2675)

- **Cargo Binstall archive metadata (`Cargo.toml [package.metadata.binstall]`):** Pins `pkg-url = "{ repo }/releases/download/v{ version }/{ name }-{ target }.tar.xz"`, `bin-dir = "{ name }-{ target }/{ bin }{ binary-ext }"`, and `pkg-fmt = "txz"`, aligning Cargo Binstall directly with the four `cargo-dist` native targets in `dist-workspace.toml` without modifying `Cargo.lock` or `MODULE.bazel.lock`.
- **Standalone convergence gate (`assets/tools/verify_release_convergence.py`, `.config/build/decapod.BUILD.bzl`, `tests/release_dependency_policy.rs`):** Dependency-free stdlib Python verifier supporting both offline `--fixture-json` regression tests (wired into Bazel `compile_data` and Cargo required `release_dependency_policy`) and live public-channel checks across crates.io sparse index, GitHub Releases, Cargo Binstall, Homebrew Tap, Nix/Cachix, GHCR multi-arch OCI indices, and local/CI PATH shadowing + `AGENTS.md` controller compatibility.
- **Exact-version integrity-verified CI template (`src/decapod/core/assets.rs::template_github_action`, `tests/init_ci_scaffolding.rs`):** Extracts exact `<!-- decapod-release: X.Y.Z -->` from `AGENTS.md`, isolates the Actions cache by `${{ runner.os }}-decapod-release-v2-${version}`, downloads the exact Linux archive plus `.sha256` from GitHub Releases, validates `sha256sum --check --status` before unpacking, and fails closed with `INCOMPATIBLE_CONTROLLER_CONTRACT` if `decapod system version` diverges.

## `[repo] backend = "state"` SQLite-Leak Elimination, Sub-Millisecond Hot Frontier & Multi-Worktree Concurrency Hardening (#2647, #2648, #2649, #2650, #2652, #2660)

- **Zero-SQLite knowledge, lesson retrieval & ambient orientation (`src/decapod/plugins/knowledge.rs`, `src/decapod/plugins/ambient_learning.rs`, `#2647`, `#2648`)**:
  - Routes `record_temporal_metadata`, `revoke_knowledge_decision`, `add_attested_knowledge`, `add_attested_superseding_knowledge`, `log_retrieval_feedback_with_item_ratings`, `decay_knowledge`, `ensure_promotion_source_active`, `lookup_promotion_event`, `load_feedback_counts_by_entry`, and `resolve_applicable_lessons` to `SidecarStateRepo` (`list_advisory_entries`, `get_advisory_entry`, `capture_advisory_with_metadata`, `append_control_record`, `list_control_records` under `refs/decapod/governance/knowledge`) when `DbBroker::new(&store.root).is_state()`.
  - Projects external `DatagramPlane::AdvisoryMemory` sidecar notes inside `resolve_applicable_lessons` as strictly advisory `LessonProvenanceClass::ExternalReference` records (`advisory_only = true`, `old_proof_applies_to_new_candidate = false`, honoring `include_external_advisory`, secret rejection, and forbidden-material filtering) with state provenance validation (`is_valid_state_advisory_provenance`), and includes entry tags in `resolve_context_state` matching.
  - Routes `ambient_learning::resolve_ambient_knowledge` (invoked by `decapod infer orientation` and `todo claim`) through `resolve_ambient_knowledge_state` when `state_runtime::is_state_project(repo_root)` is true, returning `backend: "state_sidecar"` and `UntrustedDataNotAuthority` items without touching `.decapod/data/decapod.db`.
- **Zero-SQLite policy grants, obligations, effective-grant & transition receipts (`src/decapod/core/state_backend.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/plugins/policy.rs`, `src/decapod/core/obligation.rs`, `src/decapod/core/repository_profile.rs`, `src/decapod/core/effective_grant.rs`, `#2649`, `#2650`)**:
  - Extends `SidecarStateRepo`'s `PolicyGrantStore` on `refs/decapod/policy/grants` with atomic CAS mutations (`mutate_policy_grants_cas`) persisting both `policy/approvals.json` and `policy/consumed_receipts.json`, supporting `revoke_approval`, `consume_transition_receipt_cas` (single-use `POLICY_RECEIPT_ALREADY_CONSUMED` and post-revocation `POLICY_APPROVAL_RECEIPT_REVOKED`), and `list_consumed_transition_receipts` alongside Plane 2 `ControlPlane` assurance audit logging.
  - Routes `policy::{initialize_policy_db, zone_policy_from_todo, actor_trust_level_raw, approve_action_as_with_expiry, revoke_approval_as, check_approval, consume_transition_receipt_in_workspace}`, `repository_profile::{has_active_policy_transition_approval, independent_transition_approval}`, and `effective_grant::evaluate_effective_grant` directly to `SidecarStateRepo` in `state` mode, and guards `obligation.rs` entrypoints against creating or reading `decapod.db` in `state` mode.
- **Sub-millisecond hot-frontier reads, FD-bounded batch reader, batched fast-import & multi-worktree ref locking (`src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_migrate.rs`, `#2649`, `#2650`)**:
  - Adds pure-Rust loose-ref and `packed-refs` resolution (`resolve_ref_fast`, `list_refs_with_oids`, `read_remote_url_fast`, `detect_origin_remote`) with automatic `reftable`/symref CLI fallback, bounded FD-safe `PooledBatchReader` (`MAX_POOLED_BATCH_READERS = 6`, reaped immediately on `Drop` to uphold `INV-DAEMONLESS`) paired with an immutable Git-OID-keyed `ActiveFrontierState` cache, batched multi-commit `create_unattached_commits_batch` (eliminating redundant `fast-import` and `update-ref -d` spawns across `claim_task`, `heartbeat_lease`, and `complete_task`), and daemonless per-ref kernel `flock` (`acquire_local_sidecar_ref_lock`) so parallel isolated worktrees sharing `<repo>.decapod` execute concurrent `todo`/`governance` mutations with zero `cannot lock ref` races.
  - Extends `state_migrate::seed_live_frontier_from_sqlite` with `SidecarStateRepo::{seed_migrated_completed_ids, seed_migrated_lease_ref}` so active pre-`v1` task leases (`refs/decapod/leases/*` preserving holder, `lease_generation`, `revision`, and expiry) and completed-task dependency satisfaction survive cutover idempotently.

## Container-Validation Snapshot Classification, Derived Timeout Floor, Cross-VM Custody & Validate Output Normalization (#2677, #2678, #2679, #2686)

- **Scoped ephemeral container snapshot classification (`src/decapod/core/dirty_classification.rs::is_container_store_snapshot_path`, `classify_path`, `#2677`)**:
  - Matches `.decapod/backups/container-store.<non-empty-suffix>` (excluding bare `.decapod/backups/container-store./...` and unrelated `.decapod/backups/*` files) as `DirtyFileClass::RuntimeEphemeral` in `classify_path`, preventing the exact snapshot created by `container_workspace_launch_command` from blocking `validate_commit_often_gate` while preserving fail-closed `DirtyFileClass::Unknown` classification for all other unrecognized `.decapod/` files.
- **Bounded proof-aware outer validation timeout (`src/decapod/lib.rs::derive_validate_timeout_secs_from_config`, `validate_timeout_secs_for_workspace`, `#2678`)**:
  - Replaces the static 120s fallback in `validate_timeout_secs()` with `validate_timeout_secs_for_workspace(workspace_root)` across all three validation wrapper call sites. Explicit `DECAPOD_VALIDATE_TIMEOUT_SECS` / `DECAPOD_VALIDATE_TIMEOUT_SECONDS` overrides still take precedence; otherwise accepted config (falling back to workspace config) sums `[proof.repository_contract.executions.*].timeout_seconds` with saturating addition, adds `VALIDATE_PROOF_TIMEOUT_OVERHEAD_SECS` (`120s`) when non-zero, and clamps to `[120s, 3600s]` (`MAX_DERIVED_VALIDATE_TIMEOUT_SECS`) to preserve `INV-BOUNDED-VALIDATE`.
- **Container tmpfs lease directory & cross-VM authoring binding lookup (`src/decapod/core/workspace.rs::container_workspace_launch_command`, `is_in_container_runtime`; `src/decapod/core/authoring.rs::worktree_git_dir_suffix`, `query_container_rebound_binding`, `check_authoring`, `#2679`)**:
  - Prepends `mkdir -p -m 700 {store_root}/workspace-leases &&` inside `container_workspace_launch_command`'s `seed_command` before copying `/tmp/decapod-store.db` into the tmpfs `.decapod/data` mount.
  - Exposes `workspace::is_in_container_runtime()` and adds a container-only fallback in `authoring::check_authoring` (`query_container_rebound_binding`) that matches a unique host-created `authoring_bindings` row by `(repository_id, branch)` plus exact canonical `git_dir` suffix (`worktree_git_dir_suffix`) when virtiofs/VM container mounts change `st_dev`/`st_ino`/birth-time, failing closed on host runtimes, ambiguous matches, or mismatched `git_dir`/`task_id`/`agent_id`/`lease_generation`.
- **Deterministic validate output normalization (`src/decapod/plugins/verify.rs::normalize_validate_output`, `#2686`)**:
  - Normalizes ephemeral validation epoch IDs (`ve_[0-9a-fA-F]+`), readiness scratch paths (`decapod-readiness-*`), lease countdowns (`remaining task claim lease (\d+s)`), `duration_ms`/`elapsed_ms` fields, and 10-digit `Z` timestamps to canonical placeholders while keeping all semantic gate/check pass/fail lines intact.

## Post-Release Docs Site Dispatch Step-1 Admission Architecture (`src/decapod/core/readiness_profile.rs`)

- **Two-step finite controller transition**: Because `decapod.pr-readiness.v1` enforces compiled SHA-256 digests for `.github/workflows/release.yml` paired with `.github/workflows/release-images.yml`, Step 1 keeps `.github/workflows/release.yml` and `.decapod/config.toml` unchanged on `v0.200.0` and registers `DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST` (`sha256:a07fb206e0addf823069f4b7c4cf339962e1ef635cb0bb4c0bd08dfc6de1fe3b`) in `reviewed_next_hop_workflow_digests()` and `SourceInventory::validate_release_workflow_pair()`.
- **Cryptographically pinned Step-2 patch fixture (`tests/fixtures/release_announce_docs_dispatch.patch`, `src/decapod/core/readiness_profile/tests.rs`)**: Stores the exact `.github/workflows/release.yml` patch adding `environment: release`, `actions/create-github-app-token@v2` (`owner: DecapodLabs`, `repositories: decapodlabs.github.io`), and `gh api POST /repos/DecapodLabs/decapodlabs.github.io/dispatches` (`event_type=docs-updated`, `client_payload[product]=decapod`, `client_payload[tag]=${RELEASE_TAG}`) inside `announce` under `needs.release-owner.outputs.native-owner == 'true'`. `docs_dispatch_release_workflow_next_hop_digest_matches_reviewed_patch` verifies the fixture applies cleanly and matches `DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST` byte-for-byte.
- **Docs manifest (`docs/docs.json`)**: Advances the static fallback badge from `v0.197` to `v0.200.0` (matching `docs/book/src/SUMMARY.md`) without coupling `docs/docs.json` to `Cargo.toml` during version-only `release-plz` PRs.

## Live Delegation Ceiling Wiring into Authoritative Action Admission (#2578, #2145)

- **Canonical `decapod.db` delegation lineage resolution (`src/decapod/core/effective_grant.rs::resolve_live_delegation_ceiling_for_task`, `LiveDelegationCeiling`, `record_delegation_policy_on_conn`)**:
  - `record_delegation_policy_on_conn` records `parent_lease_generation` on `task.delegation.policy` events in `events::TODO` alongside the persisted `DelegationPolicyRecord`.
  - `resolve_live_delegation_ceiling_for_task` inspects the live task row, full ancestor chain, `events::TODO` delegation policies, and accepted repository policy (`resolve_repository_policy`). Ordinary non-delegated root tasks without restrictive structured scope return `Ok(None)`, preserving existing non-delegated workflows.
  - Delegated child tasks (tasks with `parent_task_id`, targeted `child_task_id` delegation policies, or restrictive structured scopes) compose ancestor and policy layers monotonically via `compose_layers_order_independent` and fail closed (`active = false`) on broken or cyclic lineage, ambiguous or malformed scopes, candidate policy widening, inactive/revoked/expired ancestor custody, ancestor actor or `lease_generation` rotation, stale `policy_revision`, exhausted delegation depth, recipient mismatch, or expired delegation timestamps.
- **Authoritative kernel boundary policy wiring (`src/decapod/core/action_admission.rs::derive_kernel_boundary_policy`, `DelegationCeiling`, `admit_action`, `admit_action_authoritative`)**:
  - `derive_kernel_boundary_policy` replaces its previously hardcoded `delegation_ceiling: None` by wiring `resolve_live_delegation_ceiling_for_task` into `BoundaryPolicy.delegation_ceiling`, failing closed on resolution errors or inactive ceilings.
  - `DelegationCeiling` extends path and action-class enforcement with `denied_write_subpaths` and `allowed_egress_hosts: Option<BTreeSet<String>>`, ensuring delegated `WorkspaceWrite` and `NetworkEgress` requests remain strict subsets of both accepted repository policy and parent delegation ceilings (`DelegationWideningDenied`), while informational knowledge/recall/disclosure metadata in `provenance_labels` or `argument_metadata` never confers action, custody, verification, or publication authority (`is_completion_proof = false`).
  - Verified end-to-end in `tests/action_admission_2031.rs::issue_2578_live_delegation_ceiling_flows_into_authoritative_kernel_admission` and `issue_2145_knowledge_recall_disclosure_metadata_cannot_confer_authority`.

## Live Four-Plane Runtime Wiring for `[repo] backend = "state"` & Registry-Pinned `memoria-core` (#2647, #2649, #2650, #2652, #2660, #2675)

- **Central 3-way backend detection & sidecar lifecycle (`src/decapod/core/state_runtime.rs`, `src/decapod/core/broker.rs`, `src/decapod/core/witness_store.rs`)**:
  - Adds `DbBroker::effective_backend(&self) -> BackendType` and `DbBroker::is_state(&self) -> bool` alongside `is_cloud()`, backed by `state_runtime::effective_backend_for_project` (which enforces fail-closed non-downgrade when accepted config selects `Cloud` or `State` while honoring fresh `init` or in-progress cutover configs).
  - `state_runtime::{is_state_project, is_state_store_root, open_sidecar_for_project, open_sidecar_for_store, open_witness_store_for_store}` resolves `<parent>/<repo>.decapod` via `state_migrate::resolve_project_state_target`, initializes lazily when absent on an initialized `state` repo, attaches explicitly configured `[state].remote_url` as `origin`, and opens Plane 4 `HostWitnessStore` via `HostWitnessStore::open_for_store` (`open_isolated`, zero `decapod.db` fallback).
  - Extends `WitnessKind` (`WitnessKind::ALL` = 9) with `WitnessKind::AuthoringBinding` (`"authoring_binding"`, legacy prefix `"action_authoring_binding:"`) and atomic `HostWitnessStore::delete` for strictly host-local Plane 4 worktree custody bindings.
- **Complete `SidecarStateRepo` coordination surface & monotonic lease fencing (`src/decapod/core/state_backend.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_migrate.rs`)**:
  - Extends `FrontierTask` with backwards-compatible `#[serde(default)]` fields (`hash`, `owner`, `r#ref`, `parent_task_id`, `due`, `one_shot`), `TaskCompletionReceipt` with full task metadata (`status`, `hash`, `description`, `priority`, `category`, `component`, `scope`, `dir_path`, `tags`, `owner`, `r#ref`, `created_at`), and `AdvisoryKnowledgeHit` / `AdvisoryKnowledgeMetadata` with Decapod knowledge metadata (`id`, `scope`, `merge_key`, `supersedes_id`, `status`, `ttl_policy`, `expires_ts`, `claim_id`).
  - Fixes `SidecarStateRepo::release_lease` monotonicity by updating `refs/decapod/frontier/active` (`lease_generation`, clearing `assigned_to`/`lease_expires_at`/`resource_locks`, incrementing `revision`) inside the exact same multi-ref CAS transaction as deleting `refs/decapod/leases/<task>` and held `refs/decapod/resources/<hash>` refs.
  - Adds `edit_task`, `archive_task`, `comment_task` & `list_task_comments` (stream `task_comments`), `renew_lease` (`heartbeat_only` vs generation bump), `yield_lease`, `release_task_by_actor`, `handoff_task`, `complete_task_for_cli`, `list_completed_tasks` & `get_completed_task`, `list_active_leases`, `list_provisional_leases`, `list_resource_locks`, `read_manifest`, `load_frontier_state`, `record_presence` & `list_presence` (disjoint per-agent `refs/decapod/presence/<agent-id>`), and `capture_advisory_with_metadata` / `list_advisory_entries` / `get_advisory_entry`. Remote-backed repos perform best-effort `fetch_control_refs` (including `governance/*` and `presence/*`) / `fetch_writer_refs` on reads and push `refs/decapod/governance/<stream>` on `append_control_record`.
- **Full CLI, RPC, workspace, container, knowledge & validation dispatch (`src/decapod/core/todo_state.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/authoring.rs`, `src/decapod/plugins/knowledge.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/workspace_lifecycle.rs`, `src/decapod/core/workspace_ledger.rs`, `src/decapod/plugins/container.rs`, `src/decapod/core/validate.rs`, `src/decapod/core/action_admission.rs`, `src/decapod/lib.rs`)**:
  - `todo_state.rs` and `todo.rs` route all active `TodoCommand` variants and programmatic `todo::*` entrypoints (`add_task*`, `list_tasks` with `Some("open")` matching both `"open"` and `"in_progress"`, `get_task`, `get_work_claim`, `claim_task*`, `claim_status`, `heartbeat_claim_lease*`, `renew_claim_lease`, `yield_claim_lease`, `release_task_as_actor`, `complete_task_for_actor`, `handoff_task_as`, `fleet_health`, `edit_task*`, `comment_task*`, `dependency_completion_gate`, `initialize_todo_db`, `clock_in_agent_presence`, `cleanup_*`, `capture_validation_binding_at`, `ensure_validation_lease_ttl_for_actor`, `ensure_task_full_validation_plan`, `capture_execution_custody_inner`) directly to `SidecarStateRepo` while rejecting SQLite-only `Rebuild`/`Journal`/`Transfer` with `STATE_SQLITE_COMMAND_UNSUPPORTED`.
  - All 7 public functions in `authoring.rs` route to `SidecarStateRepo` + Plane 4 `HostWitnessStore` (`WitnessKind::AuthoringBinding`). `knowledge.rs` dispatches `resolve_context`, `add_scoped_knowledge_inner`, `search_knowledge`, `get_knowledge`, `knowledge_history`, and `record_promotion_event` (recording `ControlPlane` audit records under stream `"knowledge"` with `approved_by != actor`).
  - Eliminates hidden `decapod.db` writes across `lib.rs` (CLI startup splits `local_sqlite_startup` vs `local_data_dir_startup`, guarding `group_broker`, `initialize_all_dbs`, `initialize_knowledge_db`, `initialize_todo_db`, and `validation_worker_lock_preflight`), `trace.rs`, `workspace_lifecycle.rs` & `workspace_ledger.rs` & `workspace_storage.rs` & `workspace_gc.rs` & `validation_runtime/rust_worker.rs` (host-local JSON ownership receipts & resource ledger), `workspace.rs` (workbranch governance seeding without `decapod.db`, zero backup snapshot blocker in state mode, container launch mounting `-v <repo>.decapod:<repo>.decapod`), `plugins/container.rs` + `policy_view.rs`, `effective_grant.rs`, `plan_governance.rs`, `validation_history.rs`, `assurance.rs`, `storage_compaction.rs`, `task_transfer.rs`, `legacy_todo_recovery.rs`, `action_admission.rs` (atomic Plane 4 `witnesses.db` + host-local flock without touching `decapod.db`), and `plugins/policy.rs`.
- **Publishable `crates.io` dependency hygiene (`Cargo.toml`, `Cargo.lock`, `MODULE.bazel.lock`, `flake.nix`, `#2675`)**:
  - Replaces the Git-only `memoria-core` dependency in `Cargo.toml` with the published crates.io release `memoria-core = "=0.5.0"` (locked with crates.io SHA-256 checksum `565eceeea127f3a4bed627824a236915c1e5465f92b3a32830a621ba619626a2` and synced `MODULE.bazel.lock`), restoring clean `cargo package`, `flake.nix` (`cargoLock.lockFile` without Git `outputHashes`), and GHCR release builds across all platforms.

## Local container validation without database backup (#2592, #2641)

The local runner prepares a fresh clone from the accepted base. With an explicit candidate it fetches the task branch from the host and fast-forwards only after checking its tip and ancestry. A temporary read-only Git directory supplies the canonical policy resolver with the accepted commit, root tree, policy tree and configuration blob.

## Container custody policy contradiction detection (#2671)

When a local-backend repository configures `[custody] isolation = "container"` (or `container_workspaces = true`) without granting canonical `db.backup` snapshot authority (`[governance.db_maintenance] enabled = true` with `db.backup` allowed), `src/decapod/core/workspace.rs::container_custody_snapshot_blocker` surfaces the contradiction upfront as an observational `container_snapshot_blocker` on both `WorkspaceStatus` (`decapod workspace status`) and `ReconciliationReport` (`decapod init --dry-run` / `agent.init`). In `src/decapod/core/validate.rs::validate_git_isolation_gate`, host-side code validation checks `container_snapshot_policy_blocker` before emitting `AUTOREMEDIABLE_VALIDATION_ERROR` and fails with `CONTAINER_CUSTODY_POLICY_CONTRADICTION (container_workspace_required)` when canonical backup authority is denied, preserving default-deny `[governance.db_maintenance]` while preventing dead-end remediation loops. Verified by `tests/container_custody_policy_contradiction_2671.rs`.

## Decapod `v0.x` Four-Plane `[repo] backend = "state"` (`<repo>.decapod`), Embedded `changelog_reader` & Migration Architecture (#2647, #2648, #2649, #2650, #2652, #2660)

- **Zero-write read-only & schema-init broker + Plane 4 host-local witness isolation (`src/decapod/core/broker.rs`, `src/decapod/core/pool.rs`, `src/decapod/core/witness_store.rs`, `src/decapod/core/action_admission.rs`, `#2648`)**:
  - `DbBroker::with_conn` suppresses SQLite `events(stream='broker')` writes on read-only operations and idempotent `*.init` schema-ensure DDL operations (which constituted 91.76% of rows in real 838.49 MiB `decapod.db` telemetry) by default, recording lock-free atomic counters + a bounded 64-entry ring via `broker::read_audit_telemetry()`; explicit opt-in SQLite auditing remains available via `DbBroker::with_read_audit(true)` or `DECAPOD_AUDIT_READ_EVENTS=1` with unchanged pool-before-audit lock ordering. `StoragePool` uses `RwLock<()>` so concurrent reads run in parallel while writes remain fail-closed on lock poison.
  - `WitnessStore` / `HostWitnessStore` isolates all 8 security-critical Plane 4 custody artifacts (`AdmissionNonce`, `AdmissionDecision`, `AdmissionDenial`, `ExecutionClaim`, `ExecutionWitness`, `ReconcileReceipt`, `WorktreeFlowTaint`, `TaskFlowTaint`) into host-local `<data_root>/witnesses.db` (never committed to Git), with read-only fallback to legacy `decapod.db::request_dedupe` and O(N) primary-key keyset lifting (`request_id > cursor` in batched `BEGIN IMMEDIATE` transactions) via `HostWitnessStore::migrate_from_legacy_db`. `action_admission.rs` reads `HostWitnessStore` first and persists durably to Plane 4 alongside legacy compatibility so pruning `request_dedupe` cannot destroy active witnesses or replay guards.
- **First-class `[repo] backend = "state"` peer alongside `"local"` & `"darkmatter"` (`src/decapod/cli.rs`, `src/decapod/core/backend.rs`, `src/decapod/core/state_backend.rs`, `src/decapod/core/dactyl.rs`, `#2652`, `#2660`)**:
  - Adds `[repo] backend = "state"` (alias `"sidecar"`) as a non-breaking additive `0.x` peer alongside `"local"` (default SQLite) and `"darkmatter"` (hosted cloud), preserving both existing backends untouched while holding any `v1.0.0` tag.
  - Separates immutable per-commit repository governance (`<repo>/.decapod/`, Plane 1) from mutable multi-agent operational state in an adjacent sibling Git repository (`<parent>/<repo>.decapod` <-> `<org>/<repo>.decapod`, Planes 2 & 3) and strictly host-local security custody (`<repo>/.decapod/data/witnesses.db`, Plane 4). `BackendRoute::State` rejects cloud URIs/bearers and `dactyl.rs` fails closed rather than silently falling back to SQLite. `decapod init --backend state` automatically initializes `<parent>/<repo>.decapod` and prints Terraform state/ops remote instructions.
- **`<repo>.decapod` sidecar engine powered by pure-Rust `memoria-core v0.2.0` (`src/decapod/core/sidecar_state.rs`, `#2647`, `#2649`)**:
  - **Plane 2 Knowledge Plane:** Disjoint per-agent writer refs (`refs/decapod/writers/<writer-id>`) write `GlacierV2Record` (`DatagramPlane::AdvisoryMemory`) segments + SHA-256 verified overflow blobs (`note-data/aux/<xx>/<sha>.blob`) with zero push contention across 100 concurrent agents and zero commits in the project repo; external non-coding Memoria agents write directly via `capture_external_memoria_note` without project-repo access. Uses `--filter=blob:none` for network remotes, `--no-local` + `receive.unpackLimit=1` + `receive.fsckObjects=true` + daemonless kernel `flock` (`acquire_local_remote_lock`) for local bare filesystem remotes (zero overhead on network remotes), verified 4/4 consecutive 100-agent soak runs with `git fsck --full` exit 0.
  - **Plane 3 Orchestration Plane:** Keeps `refs/decapod/frontier/active` strictly `O(|active|)` (sharing one `GitBatchReader` across frontier + leases: flat 29.4–30.9 ms across 0 -> 100K archived `MMBA0002` Glacier records at 27.65 B/record), supports single-commit `add_tasks_batch`, acquires exclusive per-task (`refs/decapod/leases/<task-id>`) and per-resource (`refs/decapod/resources/<sha256>`) locks atomically via `atomic_push_refs_cas` / `atomic_update_refs_local`, enforces monotonic `lease_generation`/`revision` fencing and DAG acyclicity, atomically archives `TaskCompletionReceipt` (`DatagramPlane::ControlPlane`) while deleting lease/resource refs on `complete_task`, surfaces explicit `LocalProvisionalOffline` claims with fail-closed offline completion and deterministic reconnect reconciliation (`reconcile_provisional_leases`), and rejects any `AdvisoryMemory` record submitted as `ControlPlane` proof (`AUTHORITY_WALL_VIOLATION`).
- **O(N) streaming SQLite -> `state` migration, verification & rollback (`src/decapod/core/state_migrate.rs`, `#2650`)**:
  - Uses bounded SQL `GROUP BY` bloat aggregation, eager `WITHOUT ROWID` probing, `O(N)` `rowid` / primary-key keyset pagination across all tables and live domain seeders, batched frontier insertion, and `*.init` + read-only broker bloat reclamation (qualified on an APFS clone of the real 838.49 MiB `DecapodLabs/decapod` `decapod.db`: 36 tables / 1,505,382 rows migrated in 26.74 s at 244.9 MB peak RSS, shrinking 838.49 MiB -> 32.33 MiB / 25.93x smaller with `git fsck --full` exit 0 and 36/36 SHA-256 verification parity in 4.33 s), atomically switching `[repo].backend` to `"state"` on cutover and restoring `"local"` + exact backup SHA-256 on non-destructive `--rollback`.
- **Embedded binary `changelog_reader` & `crates.io` update check (`assets/build/compress_constitution.rs`, `.config/build/decapod.BUILD.bzl`, `src/decapod/core/assets.rs`, `src/decapod/core/docs_cli.rs`, `src/decapod/lib.rs`, `docs/trust-and-egress-inventory.md`)**:
  - Embeds a deterministic gzip-compressed slice of the 25 most recent `CHANGELOG.md` releases into the compiled binary at build time (`EMBEDDED_CHANGELOG_GZ`), served offline by `decapod docs changelog` (`decapod.changelog-reader.v1`) with Keep-a-Changelog parsing, automatic repo entrypoint version/backend detection, structured deprecation/sunset/breaking/config-migration notice extraction, and optional `crates.io` latest-version checks (`--check-update`, registered under `crates_version_check` and degrading cleanly offline). Wired into `AGENTS.md` and agent entrypoint templates within existing line/word/byte budgets.
- **Source discovery bound alignment (`src/decapod/core/init_reconciliation/mod.rs`)**:
  - Aligns `init_reconciliation::MAX_FILE_BYTES` (4 MiB) and `MAX_TOTAL_BYTES` (16 MiB) with `source_policy::regular_source_hash` so Bazel `MODULE.bazel.lock` (>1 MiB with `crate_universe` graphs) remains discoverable without weakening per-file bounds.

## Recovery after interruption and policy changes

The durable transition record owns the last confirmed phase. A replacement host cannot infer application from silence. `tests/recovery_freshness.rs` exercises serialized handoff, replay against a shared operation log and independent checks over temporary Git commits. This fixture does not establish exactly-once execution across independent stores.

## Measured tool lookup in shared installations (#2645)

The repository host resolves installed tools and inspects each declared directory within its existing entry budget. For mixed Unix installations it seals the measured names and canonical targets into the invocation. The native runner materializes links inside owned scratch and checks their membership before and after the process.

## Obligation Preservation Across Compaction/Replacement, Context-Pressure Parity, and Cross-Repo Historical Recovery (#2631, #2579, #2619)

- **Bounded revision-anchored obligation recovery & action-time admission (`src/decapod/core/obligation_ledger.rs`, `#2631`)**:
  - Adds `LiveGovernedState`, `TranscriptHint`, `ObligationRecoveryQuery`, `RecoveredObligationItem`, `ObligationRecoveryPage` (`decapod.obligation-recovery.v1`), `recover_obligations_paginated`, `ActionAuthorityRequest`, `ActionAdmissionVerdict`, and `admit_obligation_action`.
  - Purely read-only and idempotent: repeated reads never mutate claims or duplicate obligations. Prioritizes blockers deterministically, bounds serialized pages to `max_bytes` with a revision-anchored cursor (`rev:<observed_revision>:offset:<n>`) that fails closed on branch movement (`stale_cursor_revision`), separates untrusted transcript hints from verified state, ignores age/compaction/prose/forged completions/issue closure without verified evidence, and refuses dependent actions (`dependent_action_permitted = false`) whenever mandatory constraints are unestablished, pages are truncated, or blockers remain.
  - `admit_obligation_action` rechecks live custody actor/generation, `policy_digest`, `observed_revision`, scope, mandatory constraints, and open obligations at action time, refusing stale authority after policy changes, branch movement, or custody transfers.
- **Context-pressure parity & full delivery-cost comparison (`src/decapod/core/retrieval_attribution.rs`, `#2579`)**:
  - Adds `ContextPressureRunMode` (`UninterruptedControl`, `AfterCompaction1..3`, `ColdReplacementNoTranscript`), `ObligationRecoveryPressureRun`, `ObligationRecoveryComparisonReport` (`decapod.obligation-recovery-pressure-comparison.v1`), and `compare_obligation_recovery_runs`.
  - Verifies exact parity across uninterrupted control, three compactions, and cold zero-transcript replacement under a frozen small byte cap forcing pagination, reporting tool schema tokens, cached vs uncached input tokens, follow-up pages, total delivered bytes, latency, false completions (`0`), and stale permits (`0`).
- **Read-only cross-repository & historical-SHA recovery (`src/decapod/core/cross_repo_recovery.rs`, exported in `src/decapod/core/mod.rs`, `#2619`)**:
  - Adds `AuthorizedWorkspaceGrant`, `RepoShaQuery`, `ExternalMemoryHint`, `HistoricalCitation`, `HistoricalCommitRecord`, `AdvisoryMemoryLead`, `CrossRepoRecoveryReport` (`decapod.cross-repo-recovery.v1`), and `recover_across_repos_readonly`.
  - Enforces explicit repository authorization (working directory alone grants zero authority; never scans `$HOME` or copies private notes), inspects committed `.decapod/governance.json` and `.decapod/managed/specs/*` via read-only `git show <sha>:<path>` without SQLite or worktree mutations, keeps sibling repository decisions separate, and separates optional external Memoria advisory leads (`grants_authority: false`, `attests_result: false`) from verified Decapod records so governance decisions remain byte-identical whether external memory is available, unavailable, or revoked.

## Non-Weakening Host-Toolchain Path Refresh Architecture (#2633)

- **Shared `#2597` canonical verifier seam (`src/decapod/core/validation_runtime/repository_host.rs::installed_file`, `path_is_inside_checkout`)**:
  - Exposes `installed_file` and `path_is_inside_checkout` as `pub(crate)` so monotonicity adjudication reuses the exact same canonical symlink resolution, checkout-escape denial, and regular-file checks as runtime execution.
- **Monotonic host-toolchain path refresh (`src/decapod/core/repository_profile.rs::preserve_accepted_monotonic`, `host_toolchain_file_refresh_allowed`, `host_toolchain_files_refresh_allowed`, `host_toolchain_environment_refresh_allowed`, `trusted_toolchain_install_family_with_extra`)**:
  - Both `verify_accepted_transition_mode` and `verify_kernel_reconcile_config` pass `Some(checkout_root)` into `preserve_accepted_monotonic`.
  - When a pinned `program`, `toolchain_files` entry, or `environment.PATH` directory no longer exists on the current host (e.g. removed after a Homebrew upgrade), `preserve_accepted_monotonic` admits refreshing that path autonomously without `POLICY_TRANSITION_DECISION_REQUIRED` strictly when every semantic proof invariant (`command` logical identity, `args`, `directory`, `timeout_seconds >= accepted`, non-`PATH` environment, required checks, and source coverage) is preserved, the executable basename is identical, the refreshed path resolves via `installed_file()` to a canonical regular file outside the checkout, and accepted, declared candidate, and canonical target paths all belong to the same trusted system/package-manager installation family (e.g. `homebrew-arm64:<pkg>`, `homebrew-x86_64:<pkg>`, `linuxbrew:<pkg>`, `nix-store`, `system-usr-bin`, `system-usr-local-bin`, `system-usr-lib`, `apple-clt`, `macports`). For multi-platform contracts, refresh is restricted to the active host platform key.

## Freehand Executable Governance Primitives & Composed Fleet Lifecycle (#2612, #2613, #2614, #2615, #2591)

- **Instruction surface inventory, on-demand help, user-preserving regeneration & strategy-agnostic proof (`src/decapod/core/instruction_surface.rs`, `#2612`)**:
  - Inventories generated host instructions and recurring reminders across `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `orientation_packet`, and `validation_report` via `inventory_generated_instructions`, classifying every item as `EnforceableConstraint`, `EssentialDiscovery`, `OptionalGuidance`, or `ObsoleteWorkaround` (`InstructionClass`) and enforcing via `InstructionInventory::validate` that no safety constraint is removed without recording an executable `enforcing_check`.
  - Relocates optional command recipes and prose coaching behind on-demand help topics (`list_on_demand_help_topics`, `on_demand_help_topic`), renders minimal boundary-focused host instructions (`render_minimal_host_instructions`), regenerates `<!-- decapod-managed:start -->` / `<!-- decapod-managed:end -->` blocks without overwriting user-authored prose (`regenerate_managed_file_preserving_user_content`), and evaluates distinct valid shell approaches (direct edits vs agent-authored batch scripts) under identical independent proof and release rules (`evaluate_approach_against_release_rules`).
- **Bounded caller-selected wait preferences & resumable job identity (`src/decapod/core/governed_wait.rs`, `#2613`)**:
  - Separates caller wait preferences (`CallerWaitPreference`) from execution deadlines, lease TTLs, and revocation policy (`WaitPolicy`, `resolve_effective_wait`, `EffectiveWaitPlan`), clamping waits to policy bounds and remaining execution deadline with `authority_renewed = false`.
  - `GovernedJobCoordinator<C: Clock>` (with `SystemClock` and deterministic `FakeClock`) reuses `job_id` across caller detaches and reconnects without silent reruns (`execution_count == 1`) or polling loops, revoking privileges and blocking publication on cancellation, custody expiry, deadline expiry, revision supersession, and late results.
- **Voluntary working-context pruning & on-demand bounded evidence recovery (`src/decapod/core/evidence_recovery.rs`, `#2614`)**:
  - `CanonicalEvidenceStore` ingests redacted logs/diffs/proofs into compact `ScopedEvidenceRef` summaries (`CompactEvidenceSummary`), serves bounded line/byte ranges (`read_range`) with revision freshness, `truncated`/`complete`, and `unchanged_since_etag` markers, records voluntary pruning/client switches (`record_voluntary_prune`, `compaction_schedule_prescribed = false`), and verifies canonical proofs independently of untrusted/rewritten conversation transcripts (`verify_against_working_transcript`).
- **Compact runtime time/deadline/lease/resource budgets piggybacked on RPC (`src/decapod/core/runtime_budget.rs`, `src/decapod/core/rpc.rs`, `#2615`)**:
  - `build_runtime_budget_snapshot` and `TaskBudgetAccumulator` surface elapsed time, effective remaining deadline, lease margin, enforced resource limits, and optional host token/cost counters (each carrying `CounterProvenance { source, units, scope, is_estimate }`, leaving missing counters `OptionalCounter::Unknown`) piggybacked onto `RpcResponse.runtime_budget` via `RpcResponse::with_runtime_budget` with zero extra model calls, network requests, or telemetry.
- **Composed executable fleet lifecycle regression (`tests/horizon_wave4_federation_supplychain_fleet_delivery.rs`, `#2591`)**:
  - Extends the Wave 4 fleet/delivery conformance harness with `w4_2591_composed_fleet_lifecycle_zero_routine_coordination_and_stale_rejection`, composing external intent intake, heterogeneous `claude_code` -> `codex` authorized handoff (`compile_handoff_envelope_v2`), independent approaches (`#2612`), bounded job waits (`#2613`), drift detection & incident postmortem proposal (`generate_postmortem_proposal`), stale transcript/SHA rejection (`#2614`), independently executed remediation proof, runtime budget accounting (`#2615`), verified outward status (`admit_executor_dispatch` + `reconcile_independent_readback`), and separate accounting of `routine_operator_interventions` (`0` on the successful path) vs `reserved_human_decisions`.

## Recovery Checkpoint Container Coverage & Pushed-Work Recovery Architecture (#2611, #2616)

- **Recovery checkpoint container mount & allowlist evaluator (`src/decapod/core/container_custody_proof.rs`, `#2611`)**:
  - Adds `RecoveryCheckpointContainerPolicy`, `ObservedContainerState`, `ContainerMountObservation`, `ContainerMountViolation`, `RecoveryCheckpointContainerCoverageVerdict` (`FullCoverageVerified | PartialAllowlistCoverageVerified | FailedClosed`), `RecoveryCheckpointContainerCoverageReport` (`decapod.recovery-checkpoint-container-coverage.v1`), and `evaluate_recovery_checkpoint_container_coverage`.
  - Separates `allowlisted_containers` (permitted set) from `required_containers` (subset that must be running) and normalizes bind-mount sources/destinations lexically (rejecting relative paths, parent traversal `..`, sibling-prefix spoofing, and unsupported mount types) so absent optional services surface in `absent_optional_allowlisted_containers` without weakening confinement checks.
- **Daemonless pushed-work reconciliation & idempotent resumption (`src/decapod/core/pushed_work_recovery.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/mod.rs`, `#2616`)**:
  - Reuses `workspace::is_governance_only_path` (backed by `workspace_publication::is_governance_only_path`) to partition exact SHA-256 `BlobChange` maps into full vs substantive change sets via `compare_change_sets` and read-only Git extraction via `extract_git_branch_change_set` (`git merge-base`, `git diff --name-status --no-renames -z`, `git show`).
  - `reconcile_pushed_work` deterministically reconciles `LiveTaskClaim`, `RemoteBranchHead`, `ForgePullRequestState`, and `PublicationReceiptRecord` into `PushedWorkRecoveryPlan` (`decapod.pushed-work-recovery.v1`), selecting at most one canonical candidate per identical substantive change set across differing bases and governance artifacts while marking duplicate peers `AlreadyRepresented` / `Superseded` with zero destructive authority.
  - `resume_authorized_publications` rechecks live head SHA, accepted base SHA, and concurrent open/merged PRs immediately before each publication, reusing or suppressing concurrent duplicates and scoping any failed gate strictly to its affected `BlockedDeliveryRecord` while independent branches proceed.

## Portable Toolchain Symlink Resolution, Platform-Scoped Environment, and Cross-Platform Spec Determinism (#2597, #2598)

- **Canonical symlink resolution & seal retargeting guards (`src/decapod/core/validation_runtime/repository_host.rs`)**:
  - `installed_file` and `declared_path` resolve symlinks via `fs::canonicalize` while enforcing that both the declared path and resolved canonical target lie strictly outside the source checkout (`path_is_inside_checkout` against both `root` and `canonical_root`), that executables are regular files, and that `PATH` entries are directories with no empty segments or shadowed/ambiguous executable basenames across distinct directories (`reason=ambiguous_shadowed_executable`).
  - `command_invocation_for_platform` records canonical resolved paths in `Invocation.{program, toolchain_files}` and canonicalized deduplicated `PATH` directories in `Invocation.environment["PATH"]`, so version upgrades behind stable symlinks (e.g., Homebrew `/opt/homebrew/opt/rust/bin/cargo -> /opt/homebrew/Cellar/rust/<ver>/bin/cargo`) change both `invocation_digest` and `toolchain_digest`. `AuthorizedRepositoryProof.verified_symlinks` pins every observed symlink-to-canonical mapping and re-verifies it before and after execution so concurrent link retargeting fails closed with `REPOSITORY_PROOF_SEAL_MISMATCH`.
- **Platform-scoped `environment` (`src/decapod/core/repository_profile.rs`)**:
  - Extends `PlatformExecution` with optional `environment: BTreeMap<String, String>` (`#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]`) and adds `RepositoryExecution::resolve_environment_for_platform` to merge platform-scoped entries over top-level `RepositoryExecution::environment`. Empty platform `environment` maps are omitted during serialization so existing `command_contract_digest` values remain byte-identical; non-empty maps participate in `command_contract_digest`, `preserve_accepted_monotonic`, and verifier-closure reference checks.
- **Cross-platform `repo_signal_fingerprint` & `spec_input_hash` determinism (`src/decapod/core/project_specs.rs`)**:
  - `git_tracked_significant_paths` enumerates significant files via `git ls-files -z --cached --others --exclude-standard` when `project_root` is a Git checkout root (normal clone or linked worktree), eliminating `.git`-file, `.gitignore`d build-output, and path-separator variance while continuing to bind unignored source edits and falling back deterministically to `collect_significant_repo_paths_fs` with POSIX `/` normalization when outside Git or on an empty index. Both `hash_repo_signal` and `spec_input_hash` normalize `\r\n`/`\r` line endings before SHA-256 hashing, and `repo_signal_fingerprint_with_io` shares the same Git enumeration while retaining `RepoSignalIo` bounds.

## Embedded Memoria Knowledge Migration, Ambient Learning & Outcome Measurement Architecture (#2608, #2609, #2610)

- **Acyclic embedded Memoria bridge (`src/decapod/plugins/memoria_bridge.rs`, exported via `src/decapod/plugins/mod.rs`)**:
  - Implements the fixed 256-byte Memoria core datagram envelope (`MEMORIA_DATAGRAM_BYTES = 256`, `MEMORIA_MAGIC = b"MEMO"`, `MEMORIA_WIRE_VERSION = 1`, `MemoriaDatagram::{encode, decode}`) with SHA-256 header integrity, repository-ID hash binding, and truncation/bit-flip rejection, paired with length-indexed SHA-256-verified auxiliary attachment records (`AuxPayload::{Entry, Event, SnapshotMarker, Revocation}`) so arbitrary long bodies, lessons, attestations, and events round-trip losslessly outside the 256-byte wire header without depending on any sibling filesystem checkout.
  - `MemoriaRepoStore` resolves canonical repository identity across Git worktrees (`canonical_repo_identity`), rejects fork cross-mounting (`MEMORIA_FORK_ISOLATION_VIOLATION`) and ambient personal stores (`AMBIENT_PERSONAL_STORE_FORBIDDEN`), serializes writes through an exclusive `fs2` lock, recovers interrupted partial tail frames (`recover_partial_tail`), and enforces single-writer stage transitions (`LegacySqliteAuthoritative -> ShadowReadActive -> MemoriaAuthoritative -> RolledBackToLegacy`) with generation CAS version-skew checks (`VERSION_SKEW_DETECTED`).
  - `snapshot_legacy_sqlite`, `migrate_idempotent`, `shadow_read_compare`, `cutover_to_memoria`, and `rollback_to_legacy_sqlite` keep Legacy SQLite intact and recoverable while proving cutover equivalence and post-cutover rollback preservation with zero resurrected revocations.
- **Ambient learning parity engine (`src/decapod/plugins/ambient_learning.rs`)**:
  - Composes directly over `plugins::knowledge::{resolve_context, resolve_applicable_lessons, add_scoped_knowledge, get_knowledge, search_knowledge, record_promotion_event}` without adding routine commands or external services.
  - Provides `resolve_ambient_context`, `capture_ambient_observation`, `detect_ambient_signals`, `evaluate_reconsideration`, `admit_bound_promotion`, `diagnose_host_integrations`, `repair_host_integration`, and `revert_host_integration`.
- **Outcome measurement & matched trial harness (`src/decapod/plugins/knowledge_outcome.rs`)**:
  - Persists minimal versioned `OutcomeObservation` records in an append-only `knowledge_outcome_observations.jsonl` log strictly separate from knowledge bodies (`OutcomeObservationStore::record` with `idempotency_key` deduplication and `gatekeeper::contains_secret_material` redaction).
  - Evaluates Wilson 95% confidence intervals (`wilson_95_interval`), stage funnels (`summarize_observations`), and constant-condition matched trial publication (`validate_and_publish_matched_trials`) across both `BackendUnderTest::LegacySqlite` and `BackendUnderTest::Memoria`.

## Git-Backed Governance History Replay, Canonical Source Provenance, and Offline Portable Signed Observation Adapter (#2477, #2606)

- **Canonical historical governance resolution & Git-backed history replay (`src/decapod/core/governance_document.rs`, `src/decapod/core/governance_document/checkpoint_history.rs`, `src/decapod/core/observability_projections/source_provenance.rs`, `#2477`)**:
  - Exposes pure read-only historical blob helpers `governance_document::parse_historical_bytes` and `governance_document::expand_historical_section` so source-provenance readers decode `.decapod/governance.json` strictly from immutable Git objects (resolving keyed `intents`, keyed `claims`, expanded `trajectory` runs/tasks, and compact `epoch_ref` / `intent_id` references) without consulting the live checkout or introducing any new ledger or journal format.
  - Adds per-commit unchanged-journal qualification (`read_git_blob_oid_at_commit`, `first_parent_at_commit`, `checkpoint_history::parse_commit_checkpoint_trailers`): when a child commit modifies a material file while inheriting an unchanged `.decapod/governance.json` blob without a valid new `Decapod-Checkpoint:` trailer bound to its parent, prior executor, custody, task, run, and checkpoint facts remain scoped to their own parent commit rather than attaching to the child edit.
  - Replaces bare status-string receipt promotion with `qualify_historical_validation_section`, verifying typed `ValidationReceipt` integrity (`with_recomputed_hash`, schema/kind/status/`fail_count`, and evaluated `git_revision` vs containing commit) while keeping `grants_current_readiness = false` unconditionally.
  - Adds deterministic read-only `checkpoint_history::replay_governance_history` (`GovernanceHistoryReplayReport`, `GovernanceHistoryNode`, `GovernanceHistoryRevisionStatus`) reusing existing `checkpoint_history` and `merge_reconcile` semantics to report per-revision commit, parents, tree, `.decapod/governance.json` blob OID, and distinct `Verified`, `Unverified`, `Absent`, `Inaccessible` (including shallow/grafted clones), `Invalid`, and `DivergedFromTrusted` dispositions.
- **Optional offline portable signed observation import/export adapter (`src/decapod/core/interop/portable_observation.rs`, `src/decapod/core/interop.rs`, `src/decapod/core/interop/native_boundary.rs`, `#2606`)**:
  - Extends `#2272` and `native_boundary.rs` (`Boundary::ImportPortableObservation`, `Boundary::ExportPortableObservation`) with one optional offline import/export profile (`decapod.portable-signed-observation` supporting `1.0.0` and `atrib.observation.v1`, referencing `atrib` conformance concepts at `4a4eb11c72c5cd2892eb08c556855f3396be693f` with Apache-2.0/MIT synthetic fixtures) reusing Decapod's existing offline `ring::signature::ED25519` verifier (`RingEd25519Verifier`) with zero mandatory runtime, network, or new signing infrastructure.
  - Enforces a 64 KiB size bound, schema/version validation, and secret-free payload checks before persisting exact original signed bytes content-addressed under `.decapod/data/interop/portable_observations/<sha256>.envelope.json` (never writing private payloads to `.decapod/governance.json`), while separating `signer_asserted` fields from `local_association` and exposing all five verification dimensions (`signature_status`, `configured_trust`, `subject_applicability`, `witness_independence`, `local_validation`) independently with `PortableObservationAuthorityLimits::zero_elevation()`.

## Optional `[agent.routing]` Project Config Schema & Validation (#2567)

- **Strict typed schema (`src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  - Adds optional `agent: AgentConfig` (`#[serde(default, skip_serializing_if = "AgentConfig::is_default")]`) to `DecapodProjectConfig`, containing `routing: AgentRoutingConfig` (`orchestrator_policy: String` defaulting to `"primary_first"`, plus optional `primary`, `secondary`, and `tertiary: Option<AgentRouteTarget>`).
  - Enforces `#[serde(deny_unknown_fields)]` across `AgentConfig`, `AgentRoutingConfig`, and `AgentRouteTarget`, validates `orchestrator_policy`, lowercase ASCII `[a-z0-9._-]+` `harness` slugs, and non-empty trimmed `model` strings inside `AgentRoutingConfig::validate`, and invokes `parsed.agent.validate()` directly in `DecapodProjectConfig::parse` so all config loaders fail closed with `INVALID_CONFIG_SCHEMA`.
  - Initializes `agent: Default::default()` in `config_from_init_with` (`src/decapod/lib.rs`) while omitting `[agent]` during serialization when default so existing `.decapod/config.toml` files and round-trip tests remain unchanged.
- **Validator & embedded docs parity (`src/decapod/core/validate.rs`, `src/decapod/core/docs_cli.rs`, `docs/agent/config-schema.md`)**:
  - `validate_project_config_toml` invokes `typed_config.agent.validate()`, emitting zero warnings when omitted, passing cleanly on valid routes, and failing with an actionable `INVALID_CONFIG_SCHEMA` diagnostic on malformed `[agent.routing]`.
  - Adds `agent_routing_config_contract()` to `src/decapod/core/docs_cli.rs` and updates `docs/agent/config-schema.md` so generated and embedded agent schema docs document `[agent.routing]` with canonical harnesses (`antigravity`, `claude`, `codex`, `pincher`).

## Cross-Agent Historical Completion Actor Policy Architecture (#2574)

- **Target ownership projection (`src/decapod/plugins/verify.rs::VerifyTarget`)**: Carries `assigned_to: Option<String>` loaded from `tasks.assigned_to` in `load_targets` and re-verified under `ensure_target_unchanged` so historical completion checks evaluate live task custody rather than relying solely on the original validation binding assignee.
- **Scoped actor admission (`src/decapod/plugins/verify.rs::historical_completion_actor_allowed`)**: Replaces the blanket `recorded_assignee == current_agent_id` comparison across all three historical completion gates (`prepare_historical_completion_for_task`, `execute_historical_completion_for_task`, and `resolve_historical_validation_proof`) with a strict predicate: exact assignee match is always required unless `target.status == "done"` and `target.assigned_to` is empty/absent. Immutable task-journal replay (`task_journal::check_validation_binding`), `proof.verify_integration(repo_root)`, and CAS revision checks remain unchanged.
- **Unit & negative-control coverage (`tests/unit/plugins/verify_historical_tests.rs`, `tests/unit/plugins/verify_tests.rs`)**: `historical_completion_actor_policy_allows_done_unowned_reconcile_and_blocks_active_non_owner` verifies exact-owner admission, done+unowned cross-agent reconciliation, and fail-closed rejection for `open`, `in_progress`, owned `done`, and missing-target non-owner callers.

## Pre-Commit Working-State Binding and Cross-Session Reconciliation Architecture (#2526)

- **Binary-safe working-tree and Git-index snapshot capture (`src/decapod/core/completion_evidence.rs`)**: Replaces `.trim()`-based porcelain output parsing with `git_output_raw` (preserving leading XY status spaces such as `" M path"`) and adds backward-compatible `WorkingTreeEntry.{git_status, index_sha256}` populated from staged Git index blobs (`git show :<path>`) alongside working-tree disk digests via `capture_working_tree_entries`. Staged-vs-unstaged (`MM`) divergences at unchanged `HEAD` immediately fail `verify_record` (`repository_state: fail`, never `current`).
- **Separate historical validity and current applicability (`src/decapod/core/observability_projections/`, `src/decapod/core/obligation_ledger.rs`)**: Exercises `capture_observation_with`, `read_source_anchor`, `verify_anchor_freshness`, `enumerate_live_workspace_inventory`, `project_validation_plan` (`HistoricalValidity` vs `CurrentApplicability`), and `evaluate_dependent_proof_invalidation` across dirty edits, staged index changes, restored states, unrelated-scope edits, tampered/failed receipts, missing assertions, and revised dependency/oracle bindings.
- **Cross-session custody and causal witness reconciliation (`src/decapod/core/action_admission.rs`, `tests/working_state_evidence_applicability_2526.rs`, `tests/unit/core/completion_evidence_tests.rs`)**: Exercises `admit_action_authoritative`, `execute_admitted_action_confined` (`KernelExecutionWitness`), `compute_kernel_workspace_effect_digest`, `reconcile_action_effect_authoritative`, `reconcile_action_effect`, and CLI `decapod action status` / `decapod observe workspace` across independent sessions after uncertain acknowledgment.

## Contention-Resilient Complementary Claims, Anti-Crowding Context, and Dependency-Bound Proof Architecture (#2523)

- **Complementary candidate discovery in claim transactions (`src/decapod/core/todo.rs`)**: `find_complementary_claim_candidates` executes alongside `load_exclusive_claim_conflict_context` inside `claim_task_with_lease_local`'s read-consistent SQLite transaction on `exclusive_task` and `shared_resource` conflicts, scanning a bounded window of up to 32 open unclaimed tasks (short-circuiting dependency readiness checks when `depends_on` is blank to prevent lock starvation), filtering out dependency-blocked or enforced-resource-colliding tasks, ranking disjoint scopes ahead of overlapping scopes, and returning up to 5 non-reservation candidates (`is_reservation: false`).
- **Distinct-first budget ordering (`src/decapod/plugins/knowledge.rs`)**: `resolve_context` partitions remaining records into first-seen distinct `(canonical_scope, normalized_body)` entries followed by repetitious copies tagged `repetitious_guidance_deprioritized`, ensuring repetitious guidance cannot crowd out distinct rules or conflicts within the 8-record / 4096-byte budget while retaining deterministic budget-fill semantics.
- **Dependency-bound proof invalidation & non-lossy trajectory canonicalization (`src/decapod/core/obligation_ledger.rs`, `src/decapod/core/trajectory.rs`)**: Composes with `origin/master`'s `#2492` permutation-invariant `evaluate_dependent_proof_invalidation` / `evaluate_dependent_proof_invalidation_with_options` and `TrajectoryArtifact::canonicalized()` full-record deduplication so `MissingDependencyCoverage`, `ConflictingDependencyRevision`, `MaterialDependencyDrift`, and cross-obligation `OpenBlockingDefect` fail closed identically under input permutation while preserving historical receipt refs and unrelated proofs.
- **Conformance coverage (`tests/coordination_contention_conformance_2523.rs`, `tests/obligation_ledger_tests.rs`)**: Exercises 4-worker barrier contention, disjoint/overlapping/shared-resource/stale/expired scopes, small-budget conflict retention, `#2050` read-only evidence queries, `#2492` dependency counterexamples, and two-slice shared-budget invariant failure via `evaluate_constraint_relations` and `project_validation_plan`.

## Path-Scoped Guidance Normalization, Conflict Preservation, and Renewal Architecture (#2522)

- **Repository-bounded path normalization (`src/decapod/plugins/knowledge.rs`)**: `normalize_repo_scoped_path`, `normalize_relative_scope_pattern`, and `check_no_symlink_escape` normalize relative, nested-cwd, and absolute worktree paths into canonical `path:<rel>` ancestor sets inside `resolve_context` while deduplicating aliases and categorizing traversal/external paths, symlink escapes, ambiguous globs, invalid inputs, and >64 path overflow into explicit `KnowledgeContext.excluded` counters.
- **Overlapping scope conflicts & unified feedback attribution (`src/decapod/plugins/knowledge.rs`)**: `resolve_context` tracks `legacy_in_scope_merge_key:<key>` across overlapping applicable scopes so contradictory child/parent rules without explicit supersession surface in `packet.conflicts` without hiding non-conflicting adopted rules. Composes with `#2493`'s unified `apply_retrieval_feedback_event`, `ApprovedPolicy` non-vetoable ranking, bounded pre-truncation conflict detection, and `scope_matches_target` path-boundary matching while rejecting invalid/glob/traversal target scopes into `all_omitted` (`INVALID_OR_UNBOUNDED_TARGET_SCOPE`).
- **Convention & doc binding boundary enforcement (`src/decapod/plugins/aptitude.rs`, `src/decapod/core/docs.rs`)**: `normalize_convention_path` in `aptitude::scope_matches` and `normalize_binding_path` in `docs::resolve_scoped_context` reject traversal and glob patterns and enforce `/` segment boundaries so sibling prefixes (e.g., `src/billing_v2`) never inherit `src/billing` guidance.
- **Conformance coverage (`tests/unit/plugins/knowledge_tests.rs`, `tests/unit/core/docs_tests.rs`, `src/decapod/plugins/aptitude.rs`, `tests/path_scoped_guidance_conformance_2522.rs`)**: Verifies positive and negative controls across library contracts and the compiled `decapod` CLI/RPC binary.

## Strict-Proof Account Operation Signer Attachment & Enrollment Custody (#2499)

- **Centralized strict-proof account signer attachment (`src/decapod/core/cloud_client.rs::attach_account_request_proof_signer`, `attach_account_request_proof_signer_for_guard`)**:
  - Wraps `.with_device_gateway()` and checks `connector.requires_request_proof()`. On non-strict origins (e.g., loopback compatibility fixtures), returns the connector without side effects. On strict-proof origins (`https://api.decapodlabs.ai` or explicit `.with_strict_request_proof()`), attaches `ContainerBrokerDpopSigner` when `DECAPOD_CONTAINER_SIGNER_SOCKET` is set, otherwise loads an existing enrolled key from `DeviceKeyStore::for_project(origin, scope, project_root)`, and otherwise generates an ephemeral in-memory Ed25519 `DeviceKeyMaterial` (never persisted to disk) so pre-enrollment `AccountOperation::Status`, `AccountOperation::DeviceChallenge`, and keyless `AccountOperation::DeviceRevoke` requests satisfy Dactyl's `managed_bearer_proof` + `require_dpop_proof` preflight without leaving unenrolled keys in `DeviceKeyStore`.
  - Wired across all human-bearer `AccountOperation` entry points: `with_admin_session`, `connect_for_journey`, `projects`, `status_live`, `devices` (`live = true`), `enroll_device_raw` (`DeviceChallenge`), `connect_control`, `connect_existing_read_only`, `request_mfa_step_up`, and `revoke` (`revoke_all` and `revoke_key`).
- **Commit-on-success device key persistence & non-downgrading operational session resolution (`src/decapod/core/cloud_client.rs::enroll_device_raw`, `resolve_operational_session`)**:
  - `enroll_device_raw` performs `AccountOperation::DeviceChallenge` before generating any new key and persists a newly generated key via `DeviceKeyStore::save` only after `AccountOperation::DeviceEnroll` succeeds, avoiding stranded local keys on MFA step-up or transient enrollment failures.
  - `resolve_operational_session` forbids `DECAPOD_CLOUD_AUTH_SCHEME=bearer` downgrade whenever `connector.requires_request_proof()` is true, sets `strict_dpop` from `connector.requires_request_proof()`, and evaluates `device_not_enrolled | device_key_not_found | invalid_dpop_proof` before treating `AdapterErrorKind::NotFound` as an absent device-session endpoint.

## Enterprise Authentication & Read-Only Effective Config Architecture (#2483)

- **Core engine (`src/decapod/core/enterprise_auth.rs`, exported via `src/decapod/core/mod.rs`)**:
  - Defines canonical versioned schemas `decapod.principal.v1` (`PrincipalV1`), `decapod.auth-session.v1` (`StoredAuthSession`, `AuthStatusReport`, `AuthLoginReport`, `AuthStepUpReport`, `AuthRevocationReport`, `AuthLogoutReport`), `decapod.effective-config.v1` (`EffectiveConfigV1`), and `decapod.secret.ref.v1` (`SecretRefV1`) with zero new Cargo dependencies.
  - Reuses Decapod's existing Ed25519 RFC 9449 DPoP custody (`crate::core::cloud_dpop::DeviceKeyStore`, `verify_dpop_proof`), private directory enforcement (`crate::core::fs_permissions::ensure_private_dir`), repository identity resolution (`crate::core::repo_identity::resolve_repository_identity`), and credential canary scanning (`crate::core::trust_egress::scan_for_credential_leaks`).
  - `EnterpriseSessionStore` scopes session files by SHA-256 `(scope_origin, scope_repository)` strictly outside repository checkouts (verified via `verify_outside_repository`), persists atomically with mode `0600` + `O_NOFOLLOW`, zeroizes transient credential buffers on drop, and exposes `load_readonly` / `posture` without creating directories or mutating state.
  - `resolve_effective_config` merges local `DecapodProjectConfig` with validated authenticated `RemoteEffectivePolicySnapshot` data conservatively (minimum privilege on `DeliveryPolicyMode`, `observer` role and unauthenticated remote backends narrow to `observe_only`, offline mode surfaces `unobserved | unavailable` honestly).
- **Zero-write early CLI & RPC routing (`src/decapod/lib.rs`, `src/decapod/cli.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`)**:
  - Dispatches `Command::Auth`, `Command::Config`, and read-only session-free RPCs (`auth.status`, `auth.whoami`, `config.effective`) prior to `.decapod/data` initialization, startup migrations, session auto-acquisition, presence refresh, or RPC trace appends so read-only calls preserve physical zero-write invariance across CLI, stdin RPC, HTTP RPC, and library dispatch.

## Historical source and work-claim observations

The bounded source reader in `core/observability_projections/source_provenance`
uses the governance parser, section expansion and material digest over immutable
Git objects. It requests literal Git paths and NUL-delimited fields so punctuation
in filenames and imported commit messages cannot introduce unrelated contributions.
Its history walk checks a fresh cumulative checkpoint or native one-file trailer
and the exact material input before joining a trajectory that names the modified file.
The observed tree and receipt target have independent identities.
The project-check writer records its phase, command, successful check and
epoch together. The v1 receipt binds the trajectory hash without changing
the receipt encoding. The reader expands compact sections and recomputes
both hashes before associating a project prerequisite scope. Textual
decision references remain candidates. Link pagination binds to the repository,
path, Git identities, requested range, scan bounds, ordered links and decision
scan fingerprint. A partial decision scan stays partial on the last link page.

The local work-claim reader selects lease fields with task identity and checks
the connection data version around related reads. A trajectory cookie is
considered only when the workspace's governance store matches the observed
canonical store path. The task-only projection
cannot claim graph readiness. The original proof reference index remains
deduplicated while a bounded detail list retains per-row outcomes and conflicts.

## Same-Owner Expired-Lease Re-Claim Historical Completion & Stale Custody Remediation (#2390)

- **Historical validation chronology replay (`src/decapod/core/task_journal.rs`)**: `check_validation_lifecycle_step` admits `same_owner_expired_reclaim` during historical completion replay (`allow_lifecycle_progress = true`) only when `current.operation == "todo.claim"`, `current.actor == binding.assignee`, both prior and current projections remain exclusively assigned to `binding.assignee` at `binding.lease_generation` with an exclusive `LeaseLifecycle`, `prior.lease_expires_at` is `LeaseState::Expired` at `current.ts` while `task.lease_expires_at` is `LeaseState::Active`, and `validation_contract_digest` is unchanged. Live archival (`allow_lifecycle_progress = false`), released/yielded reacquisition (`TASK_CUSTODY_REACQUIRED`), other claimants, explicit `todo.renew` generation increments, and active-lease re-claims continue to fail closed.
- **Same-owner `intent_anchor` preservation & TTL warning (`src/decapod/core/todo.rs`)**: `claim_task_with_lease_local` preserves a task's existing non-empty `intent_anchor` when the current owner re-claims without an explicit `--intent-anchor` override, preventing accidental contract-digest drift. `ensure_validation_lease_ttl_for_actor` clarifies in `VALIDATION_LEASE_TTL_LOW` that post-validation `todo renew` invalidates recorded bindings and points merged candidates to `decapod todo done --id <task-id> --validated --commit <sha>`.
- **Offline integrated-candidate remediation (`src/decapod/core/validation_history.rs`, `src/decapod/core/workspace.rs`)**: `latest_integrated_candidate_for_task` inspects recorded full validation events passing journal replay and checks local ancestry against `refs/remotes/origin/<base_branch>` and `refs/heads/<base_branch>` via hardened offline `git_output` (`protocol.allow=never`). `workspace_status` consults `todo::lookup_authoring_binding` on `AUTHORING_CUSTODY_STALE` to recommend `decapod todo done --id <task-id> --validated --commit <sha>` before re-claim or renewal when an integrated passing record exists.
- **Regression & negative-control coverage (`tests/unit/core/task_journal_historical_tests.rs`, `tests/unit/plugins/verify_historical_tests.rs`)**: Verifies expired-lease same-owner re-claim completion, `latest_integrated_candidate_for_task` detection, and negative controls refusing active-lease re-claims, different-owner re-claims, post-release re-claims, and contract mutations.

## MCP schema selection and cursor identity (#2033)

The stdio adapter in `core::agent_interop::mcp` validates an optional
exact-name selection before serializing tool schemas in registry order.
A versioned digest binds the complete registry and effective session policy
context. Each continuation authenticates the selected names, byte limit and
offset under a fresh per-initialization HMAC key.

## Generic Admitted Observation Publication & Durable Recovery Lifecycle (#2405)

- **Core observation publication & obligation ledger (`src/decapod/core/cloud_observation.rs`, exported from `src/decapod/core/mod.rs`)**:
  - Enforces a clean producer-agnostic seam: external read-only producers emit a bounded composable bundle (`ObservationBundleV1` / `ObservationUnitV1`), Decapod validates schema/ordering/bounds/SHA-256 `content_digest` via `parse_and_validate_bundle` before any network call, publishes through `ObservationControlTransport` (`DactylObservationTransport` over Dactyl authenticated control RPCs `propodus_structural_projection_publish_v1` and `propodus_structural_projection_read_v1`), and verifies independent persisted readback (`commit_sha`, `tree_sha`, `unit_kind`, `unit_key`, `content_digest`).
  - Persists durable machine-local obligation state atomically (`ObservationObligationLedger` at `.decapod/data/maintenance/observation-obligations.json`) distinguishing `Required`, `InFlight`, `PublishedUnverified`, `Verified`, `Unknown`, `Failed`, and `Recovered` without fabricating verification when transport outcomes are ambiguous or readback is unsupported/unavailable.
  - Strictly preserves Local-backend zero-egress guarantees: `is_cloud == false` refuses remote publication and recovery with `OBSERVATION_LOCAL_BACKEND_DENIED` before constructing any connector or executing network I/O.
- **Enforceable lifecycle hooks (`src/decapod/lib.rs`, `src/decapod/core/workspace_gc.rs`)**:
  - `handle_agent_init` records an accepted-head obligation via `record_accepted_revision_obligation` whenever `backend == cloud` and `[repo.observation_publication].enabled == true` so newly merged accepted revisions enter the durable ledger automatically across agent invocations and context resets.
  - `workspace_gc` invokes `verify_workspace_retirement_observation_recoverable` before reclaiming merged workspaces on observation-enabled Cloud repositories, ensuring merged accepted commits are either already verified or durably recorded in the obligation ledger for fresh-process `recover_pending_obligations` via `run_configured_producer` (bounded process execution via `BoundedCommand`).

## Independent Deterministic Verification Lane, Provider Pilots, and Common Typed Evidence Bridges (#2380, #2381, #2382)

- **Core verification lane & 6-class non-collapsing assurance taxonomy (`src/decapod/core/deterministic_verification.rs`, wired in `src/decapod/core/mod.rs`)**: Establishes `VERIFICATION_LANE_SCHEMA` (`"decapod.verification-lane.v1"`) as an explicitly invoked, local-first capability strictly orthogonal to `decapod validate`, `decapod init`, release readiness, and required proof profiles. Preserves six non-collapsing assurance classes in `VerificationAssuranceClass`: `MachineCheckedTheorem` (conditional on accepted specification and TCB audit; `is_universal_proof_unconditional: false`), `BoundedDeterministicExploration` (measured coverage with no counterexample within declared bounds; explicitly not a universal proof), `ObservedCounterexample` (minimized and deterministically replayable trace), `IncompleteOrUnsupported`, `InfrastructureOrCheckerFailure`, and `StaleOrInapplicable`.
- **Live provider adapters & lossless common typed evidence bridges (`src/decapod/core/deterministic_verification.rs`, `src/decapod/core/anneal_pilot.rs`, `src/decapod/core/tear_pilot.rs`)**:
  - **Google Anneal pilot (`src/decapod/core/anneal_pilot.rs`, `#2381`)**: Inventories pure scalar predicates via `inventory_pure_scalar_predicates` (selecting `#1907`'s `CapacityAccountingState::conservation_holds`), pins upstream `google/anneal` (`f0489d845663878455604fc70e83fcebf484de7a`, `0.2.0-alpha`, `leanprover/lean4:v4.35.0`, `x86_64-unknown-linux-gnu/profile-v1`, `tcb_audit_completed = false`, `review_surface_complete = false`), strictly parses Receipt Schema v3 via `parse_anneal_receipt_v3` and evaluates against pinned `AnnealVerificationContext` via `evaluate_anneal_receipt_evidence`, and bridges every `AnnealAssuranceDisposition` losslessly onto `VerificationEvidenceRecord` via `bridge_anneal_evidence_envelope` (`CheckedTheoremConditional -> MachineCheckedTheorem`, `ScopedOrIncomplete | UnprovedOrUnsupported | WeakenedOrVacuousSpec -> IncompleteOrUnsupported` with explicit limitations, `CheckerOrInfrastructureFailure -> InfrastructureOrCheckerFailure`, `StaleOrInapplicable -> StaleOrInapplicable`).
  - **Anomaly Tear pilot (`src/decapod/core/tear_pilot.rs`, `#2382`)**: Pins `anomalyco/tear` (`0ec1fd441f5b0ab795ccaf195c20804da3d31a1a`, `tear-cli 0.3.1`, MIT), exercises Decapod's real repository-local SQLite custody state machine (`claim_task_with_lease`, `renew_claim_lease`, `yield_claim_lease`, `update_status`, `get_task`, and `request_dedupe` reconciliation) in disposable `TempDir` stores via `run_custody_exploration`, shrinks fault-injected violations into `tpbt1_decapod_` replay tokens replayed in fresh isolated stores via `replay_from_token`, and bridges every `TearAssuranceDisposition` losslessly onto `VerificationEvidenceRecord` via `bridge_tear_exploration_result` (`BoundedExplorationNoCounterexample -> BoundedDeterministicExploration`, `CounterexampleObserved -> ObservedCounterexample` carrying the exact `tpbt1_decapod_` replay handle, `InconclusiveOrUnsupported -> IncompleteOrUnsupported`, `InfrastructureOrUsageFailure -> InfrastructureOrCheckerFailure`, `StaleOrInapplicable -> StaleOrInapplicable`).
  - **End-to-end discovery, canonical SQLite custody, replay & applicability**: `discover_verification_providers` embeds live offline probe facts (`ProviderLiveProbeSummary`) from `anneal_pilot::discover_anneal_capability()` and `tear_pilot::discover_tear_capability()`. `run_verification_obligation_with_provider` executes live `ProviderRunInput::TearCustody` or `ProviderRunInput::AnnealReceiptV3`, persists canonical `VerificationEvidenceRecord` into `.decapod/data/decapod.db` (`events::VERIFICATION`, `event_type = "verification.lane.evidence"`, zero new databases or daemons), and `replay_verification_evidence` executes live `tear_pilot::replay_from_token` in a fresh disposable store for persisted `tpbt1_decapod_` records. `evaluate_verification_applicability` and `consume_verification_evidence_for_obligation` invalidate both Anneal and Tear evidence identically to `StaleOrInapplicable` on commit/tree/spec/model/config/toolchain/provider drift while guaranteeing `grants_validation_or_release_readiness: false`, `validate_pass_implies_verification: false`, and `ordinary_validate_unchanged: true`, and `bridge_formal_obligation_verdict` reconciles `#1907` without modifying `#1907` or `#2174`.

## Physically Zero-Write Read-Only Observability RPC Dispatch and Ephemeral SQLite Snapshot Isolation (#2247)

- **Early read-only RPC dispatch & trace suppression (`src/decapod/lib.rs`)**:
  - Adds `is_allowlisted_readonly_observe_rpc(op)` backed by `core::observability_projections::ALLOWLISTED_OBSERVE_RPC_OPS`.
  - Adds an early `Command::Rpc(rpc_cli)` match arm in `run()` before the shared Local startup fallback (`ensure_storage_dir`, `migration::check_and_migrate_with_backup_report`, `workspace::prune_stale_worktree_config`, `todo::clock_in_agent_presence`), validating `.decapod/config.toml` read-only via `load_project_config_if_present(&workspace_root)?` so invalid/unsupported backend configurations still fail closed with zero writes before invoking `run_rpc_command`.
  - Guards both `trace::append_trace` call sites (`emit_rpc_error_response` and `dispatch_rpc_request_internal`) with `if !is_allowlisted_readonly_observe_rpc(&request.op)` so CLI `--op`, `--stdin`, HTTP loopback, and `execute_library_rpc` observation calls never write `.decapod/data/traces.jsonl`.
- **Zero-write SQLite live-WAL snapshot seam (`src/decapod/core/storage_lock.rs`, `src/decapod/core/db.rs`)**:
  - Adds `StorageLock::acquire_existing_shared_readonly(db_path, timeout) -> Result<Option<Self>, DecapodError>` opening `*.lock` strictly with `File::open` (`O_RDONLY`, returning `Ok(None)` on `NotFound`) while preserving `STORAGE_LOCK_TIMEOUT` contention detection against active exclusive maintenance locks.
  - Adds `ReadonlySnapshotConnection` (wrapping `dactyl_db`-backed `Connection` + `tempfile::TempDir` with `Deref<Target = Connection>`) and `db::db_connect_readonly_snapshot_bounded(db_path, timeout)` which copies `decapod.db` plus any active `-wal`/`-journal` sidecars into a private temp directory, performs temp-copy-only WAL passive checkpointing / journal recovery, and opens the temp copy via Dactyl `AccessMode::ReadOnly`.
  - Wires `observability_projections::snapshot::open_sqlite_readonly`, `projection_budget::project_events_read_only`, and `telemetry::collect_workspace_diagnostic_telemetry` onto `db_connect_readonly_snapshot_bounded`, eliminating `decapod.db-shm` offset-104 reader-mark mutations and `decapod.db.lock` creation while preserving visibility of newly committed uncheckpointed WAL events.

## Managed Spec Projection Conflict Preview and Deterministic Recovery (#2108)

- **Read-only scratch-object merge preview (`src/decapod/core/workspace_reconcile.rs`, `src/decapod/core/workspace.rs`)**: `preview_branch_reconciliation` and `preview_workspace_reconciliation` run `git merge-tree --write-tree --name-only --no-messages -z` against immutable resolved `base_commit` and `head_commit` SHAs using a disposable scratch `GIT_OBJECT_DIRECTORY` (`merge_preview_objects`) with a C-quoted `info/alternates` entry pointing to `git rev-parse --path-format=absolute --git-path objects`. This keeps repository loose objects, the index, and the working tree unchanged (including from linked worktrees and paths containing spaces or escapes). `check_merge_conflicts_for_branch` delegates to this preview and reports all six conflict families (`managed_spec_projection`, `authored_spec_review`, `managed_spec_manifest`, `governance_lineage`, `reviewed_configuration`, `source_conflict`, plus `manual_review` fallback).
- **Deterministic projection-only recovery (`src/decapod/core/workspace_reconcile.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`, `src/decapod/core/governance_document.rs`)**: Exposes read-only `preview_reconcile_merge` sharing `compute_reconciled_merge` with `reconcile_merge`. `apply_workspace_reconciliation` refuses dirty worktrees, active merges, protected branches, blocking conflicts (`authored_spec_review`, `reviewed_configuration`, `source_conflict`, governance policy/authority conflicts), and concurrent accepted-base advances before mutating Git state; pins `git merge --no-commit --no-ff <base_commit>` to the immutable base SHA; merges non-overlapping managed spec prose (`try_merge_managed_spec_blobs` with generated-block normalization and `git merge-file -p` verification); restores a valid committed manifest baseline when conflicted; runs `governance_document::reconcile_merge` and `project_specs::refresh_specs_from_codebase`; re-verifies accepted-base immutability; optionally records a governed merge checkpoint and commit (`--commit`); and inspects `project_specs::verify_publication_spec_reviews` to surface post-merge `STALE_SPEC_REVIEW` / `SPEC_REVIEW_REQUIRED` obligations alongside explicit `completed_steps`.

## Hosted Lease Renewal Local Custody Preflight (#2336)

- **Custody-first hosted renewal dispatch (`src/decapod/core/todo.rs`, `src/decapod/core/cloud_workspace.rs`)**:
  - `run_cloud_todo_command_with_factory` and `run_cloud_todo_command_with_store` intercept `TodoCommand::Renew` (covering both `renew` and `renew --heartbeat`) via `dispatch_cloud_renew` after `check_cloud_todo_preflight`, validating actor and `lease_seconds` (`validate_cloud_renew_inputs`) and routing directly to `cloud_heartbeat_or_renew_lease` without constructing a `CloudTodoStoreFactory` task store or spinning up an unused Tokio runtime.
  - `CloudCustodyStore::find_custody_for_task` shares `find_matching_custody` with `CloudCustodyStore::has_custody_candidate`, which checks machine-scoped local custody records against `(task_id, actor, is_compatible_cloud_project_id, optional repository)` before `cloud_heartbeat_or_renew_lease` calls `DactylProofControlTransport::from_context`.
  - Missing or mismatched local bindings fail closed with `CLOUD_CUSTODY_UNBOUND` before external transport or Cloud authentication and without touching `.decapod/data/decapod.db`, while a compatible local custody candidate still enters `DactylProofControlTransport::from_context`, exact `&routed.canonical_name` lookup via `find_custody_for_task`, and `expected_generation` fencing validation.

## Sender-Bound Cloud Consent Request & Readback Architecture (#2322, #1949, #2294)

- **DPoP agent vs. legacy human RPC routing (`src/decapod/core/repository_policy_approval.rs::cloud`)**:
  - Introduces `GOVERNANCE_AGENT_RPC = "propodus_governance_agent_v1"` alongside `GOVERNANCE_RPC = "propodus_governance_v1"`. `governance_rpc_for_session(bearer)` routes DPoP device sessions (`cloud_dpop::is_dpop_access_token`) over `/functions/v1/decapod-onboarding/cloud-control` to `propodus_governance_agent_v1` (matching Propodus `#570` `102`/`103`/`104` and `device-sessions.ts`), while preserving `propodus_governance_v1` for legacy bearer JWT sessions.
  - `request_consent` and `poll_consent_with_decision` enforce `require_dpop_session(&bearer)` (`CLOUD_CONSENT_DPOP_REQUIRED`), execute `control_request_with_metadata`, and classify post-send/transport/5xx/`outcome_unknown` errors via `classify_dactyl_error` into structured `CloudConsentStatus::Uncertain` results preserving the stable `request_id`/`operation_id` without conflating them with definitive 4xx refusals.
  - `evaluate_poll_response` independently checks exact candidate subject binding, confirmation-link bounds (`validate_consent_url`), client-side expiry timestamps, authority-generation continuity (`current_generation_matches`), and live provider authority via a follow-up `resolve_live_decision_with_connector` call before marking `live_valid = true` and permitting consumption.
- **CLI & Cloud backend SQLite isolation (`src/decapod/plugins/policy.rs`, `src/decapod/core/cloud_workspace.rs`)**:
  - Exposes `PolicyCommand::Request` (exclusively for sender-bound DPoP Cloud consent requests; fails closed with `CLOUD_CONSENT_BACKEND_REQUIRED` on Local repositories after `#2294`/`#1949` removed Local WebAuthn ceremonies) alongside `PolicyCommand::Poll` and `PolicyCommand::Consume { cloud_request_id }` in `run_policy_cli_in_workspace` (usable by basic-trust agents without `policy.control` escalation). On Cloud-backend repositories (`DbBroker::new(&store.root).is_cloud()`), `consume_transition_receipt_in_workspace` returns `build_cloud_consumed_receipt` directly for `cloud_governance_decision` receipts without opening or mutating `.decapod/data/decapod.db`, while Local repositories and Ed25519 receipts continue persisting through `persist_verified_transition_receipt`.
  - `HostCloudRelayHandler` in `src/decapod/core/cloud_workspace.rs` allowlists `propodus_governance_agent_v1` read actions (`poll_request`, `verify_decision`, `resolve_live_decision`, `status`) on `ProofControlRead` and strictly `request_exception` on `ProofControlWrite`.

## Cloud Authenticator Browser Handoff, Masked Verification, and AAL2 Session Resumption (#2042)

- **Dedicated Cloud MFA module (`src/decapod/core/cloud_mfa.rs`, `src/decapod/core/mod.rs`)**: Isolates first-party MFA browser handoff URL generation and strict validation (`mfa_handoff_url`, `validate_mfa_handoff_url`), multi-surface secret/MFA redaction and JSON omission (`redact_mfa_text`, `omit_sensitive_mfa_json`, `sanitize_diagnostic`, `contains_sensitive_mfa_or_token_material`), zeroizing 6-digit TOTP entry (`MfaCode`, `read_masked_totp_code`, `read_masked_totp_code_tty`), and the interactive challenge/verify/reconcile state machine (`MfaStepUpTransport`, `run_interactive_mfa_step_up`).
- **Session refresh and operation resumption (`src/decapod/core/cloud_client.rs`, `src/decapod/core/todo.rs`, `src/decapod/lib.rs`)**: `acquire_for_journey` tracks whether a session was freshly exchanged in the current invocation so `resolve_operational_session_with_mfa_refresh` (shared by `connect_for_journey` and `connect_control`) refreshes a previously saved AAL1 human session via `refresh_human_session_for_mfa_step_up` (adopting an upgraded AAL2 origin session or rotating the refresh token under `Phase::Refreshing` -> `Phase::Ready`) without discarding custody or falling back to local SQLite. `bootstrap_cloud_session_interactive` handles `CloudAuthStatus::MfaRequired` inline during initial and post-OAuth polling so first-time users complete browser MFA within the original `decapod init` or `decapod cloud login` setup flow, while `cloud_todo_diagnostic_with_auth` preserves sanitized `authorization_url` alongside `operation_id` for agent-triggered config-first operations.

## Dactyl v0.26.0 Integration and Portable `#166`/`#168` Refusal Wiring (`#2277` Phase 3)

- **Registry pin & lockfile verification (`Cargo.toml`, `Cargo.lock`, `MODULE.bazel.lock`, `tests/release_dependency_policy.rs`)**: Pins `dactyl-db = { version = "=0.29.0", features = ["sqlite", "neon"] }` from `crates.io` (`212dd32b6f43ba9c496a2350a271950cfccb329b6d4a5372a8f13f88acb3c460`, upgraded from `=0.26.0` with `MODULE.bazel.lock` synced) with zero unrelated lockfile churn while preserving all patched security floors (`quinn-proto`, `quinn-udp`, `rustix`, `serde_json`).
- **Transport, control-plane, and RPC error classification (`src/decapod/core/error.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_proof.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**:
  - Adds all 12 portable `#166`/`#168` `CloudAuthErrorCode` variants (`CapabilityUnsupported`, `StaleCursor`, `CursorExpired`, `CursorVersionMismatch`, `CursorScopeMismatch`, `SnapshotChanged`, `SnapshotStale`, `GenerationMismatch`, `ReferenceNotFound`, `ReferenceRedacted`, `ReferenceExpired`, `ReferenceDigestMismatch`) with explicit `effective_failure_class()` mappings.
  - Adds tailored `diagnostic_for_status_code` arms in `src/decapod/core/cloud_client.rs` that preserve exact error codes and emit Decapod-surface recovery guidance without raw DB/HTTP workarounds or local SQLite fallback.
  - Expands `lib.rs::classify_decapod_error_for_rpc` so `DecapodError::DactylError` carrying any structured portable status code (including `AdapterErrorKind::{Capability, Protocol, NotFound, Corrupt}`) routes through `cloud_client::transport_error_ref_for_operation` rather than degrading to generic `"rpc_error"` or `"storage_corrupt"`.
  - Updates `rpc::classify_failure` so `cursor_scope_mismatch` and `reference_redacted` map to `AuthorityRequired`, stale cursor/snapshot/generation/reference-expiry codes and `receipt_cursor_mismatch` map to `StaleState`, `reference_digest_mismatch` maps to `FailedProof`, `reference_not_found` maps to `InvalidInput`, and `capability_unsupported` maps to `Unsupported`, all with `retry_safe = false`.
  - Updates `cloud_proof::map_dactyl_control_error` to map all 12 portable codes into typed `CloudControlError` responses (`Conflict` 409, `EntitlementForbidden` 403, `InvalidRequest` 404/501).

## Linux OverlayFS Kernel Mount-ID Scratch Retirement Guard (`src/decapod/core/workspace_gc/scratch_driver.rs`, `src/decapod/core/workspace_gc.rs`, #2396)

- **Delegation-first `RunnerBackendDriver` wrapper (`OverlayFsAwareScratchDriver`, `OverlayFsAwareLocalScratchDriver`)**: `retire_scratch_via_dactyl_driver` executes through `dactyl_db::retire_owned_resource` backed by `OverlayFsAwareLocalScratchDriver`, which always delegates `inspect_target`, `stop_target`, `delete_target`, and `check_storage_headroom` to `dactyl_db::LocalScratchDriver` first. Any success or any refusal other than `RefusedPathBoundaryViolation` with `reason_code == "mount_crossing"` is returned untouched.
- **Linux `statfs` + `SYS_statx` kernel mount-ID verification (`LinuxKernelMountInspector`, `KernelMountId`)**: Only on `target_os = "linux"`, when `LocalScratchDriver` refuses with `mount_crossing`, the wrapper checks `libc::statfs(canon_root).f_type == OVERLAYFS_SUPER_MAGIC` (`0x794c7630`) and queries `libc::syscall(libc::SYS_statx, AT_FDCWD, path, AT_SYMLINK_NOFOLLOW, ...)` using an explicit 256-byte UAPI `LinuxStatx` struct (glibc and musl portable). It prefers `STATX_MNT_ID_UNIQUE` (Linux 6.8+) and falls back to `STATX_MNT_ID` (Linux 5.8+), failing closed with `mount_crossing` on non-OverlayFS roots or when no kernel mount ID is returned.
- **Full path, sidecar, scan, and post-order deletion re-verification**: On a verified OverlayFS root, the wrapper re-enforces authorized-root allowlist membership, absolute path and `..` traversal rejection, `.git` and `.dactyl-active.lock` protection, non-symlink `.dactyl-ownership.json` sidecar verification on the same kernel mount ID, iterative no-follow subtree scanning, and per-entry mount-ID verification immediately before unlinking files or removing directories. Refusal errors from `retire_scratch_via_dactyl_driver` preserve `raw_receipt.detail` and emit sanitized non-path mount diagnostics (`mount_boundary_diagnostic`).

## Cooperative Single-Candidate Wall-Clock Budget & Batched Ref Uniqueness in Workspace GC (#2281)

- **Shared planning deadline & lazy context initialization (`src/decapod/core/workspace_gc.rs`)**: `run_gc_inner` and `run_gc_with_providers` compute one `started: Instant` and `deadline = deadline_from_options(started, options)` shared across `GitHubCliMergeProvider`, `collect_workspaces`, `evaluate_checkout_candidate`, `reclaim_build_scratch_candidate`, `evaluate_staleness_and_merge`, `verify_merge_checked`, `check_uniqueness_preservation`, `build_legacy_backfill_entry_until`, and `load_worktree_index_bounded`. `GitHubCliMergeProvider` resolves repository/base metadata lazily via `OnceLock`, and `collect_workspaces` initializes `CheckoutEvaluationContext` (worktrees, Local tasks, base branch, canonical refs) lazily on the first checkout candidate so pure scratch passes and short budgets do not spend wall-clock time on unused Git subprocesses.
- **Explicit `BudgetExpired` deferral without partial state (`BoundedResult`, `MergeCheck`, `StalenessEvaluation`, `UniquenessCheck`, `CandidateOutcome`)**: Every planning Git subprocess uses `remaining_timeout(deadline, CONTROL_TIMEOUT)`, and every phase checks `deadline_expired(deadline)` before admitting `would_reclaim`, `legacy_plan`, `skipped`, or cleanup effects. When planning expires on any candidate (including a single final candidate), `collect_workspaces` leaves the candidate intact on disk and in the ledger, withholds partial byte totals and cursor advancement, sets `report.budget_exhausted = true`, and records `report.remaining_candidates = total_entries.saturating_sub(idx)`.
- **Batched canonical ref inventory (`load_canonical_refs`, `check_extra_local_refs`)**: Reads `git --no-replace-objects -C <main_repo> for-each-ref --format=%(refname) %(objectname)` once per pass into `canonical_refs_cache`, reuses it for verified base OID lookup, linked-worktree branch/stash short-circuits, and O(1) exact `(refname, objectname)` comparison in `check_extra_local_refs` before running `git_is_ancestor_bounded` only on unmirrored commit refs.
- **Cooperative directory byte and ignored-asset scans (`src/decapod/core/workspace_storage.rs`, `src/decapod/core/workspace.rs`)**: Adds `measure_directory_bytes_until`, `measure_directory_bytes_with_seen_until`, `git_tracked_files_until`, `find_ignored_nonreproducible_assets_until` (checking `git ls-files --others --ignored --exclude-standard -z` before tracked-file enumeration and returning `None` on deadline expiry), and `workspace::worktree_is_dirty_with_timeout` so interrupted scans fail closed into candidate deferral rather than returning partial bytes or false-clean results.

## Cached Task-ID Regexes, Ephemeral Progress Writes, and Structured `project-check` Timeout Supervision (#2116)

- **Static regex caching (`src/decapod/core/workspace.rs`, `src/decapod/core/validate.rs`, `src/decapod/lib.rs`)**:
  - Caches the branch task-ID extractor pattern in `task_id_branch_regex()` (`OnceLock<Regex>`) inside `extract_task_ids_from_branch`, eliminating repeated `fancy_regex::Regex::new` compilation across `initialize_workbranch_governance`, `validate_publication_bundle_currency` -> `get_workspace_status` -> `check_authoring`, and `workspace ensure` without changing extracted ID semantics.
  - Caches the static health-purity regex in `validate_health_purity` (`OnceLock<Regex>`) and the branch hash regex in `branch_contains_todo_ticket_id` (`OnceLock<fancy_regex::Regex>`).
- **Zero-fsync atomic ephemeral worker progress & refresh tracking (`src/decapod/core/validate.rs`)**:
  - Replaces double-`fsync` `write_private` writes on `DECAPOD_VALIDATE_PROGRESS_PATH` with private `0600` temp-file + `fs::rename` (`write_ephemeral_progress_file`), removing ~240 temp-directory fsyncs per validation run while maintaining atomic visibility for the parent timeout supervisor.
  - Tracks completed in-worker spec-refresh actions (`record_validation_refresh_action`) in `ValidationProgressState` alongside `gate`, `state`, and `elapsed_ms` (reset at `run_validation_for_actor` start, updated during `validate_user_store_blank_slate`, `validate_repo_store_dogfood`, `validate_project_specs_docs`, and `validate_project_specs_layout`).
- **Supervisor timeout snapshot capture (`src/decapod/lib.rs`)**:
  - Parses `ValidationTimeoutSnapshot` (`read_validation_progress_snapshot`) in `run_validation_in_child_process_for_actor_and_snapshot` before removing `progress_path` on timeout or worker error, threads it through `run_validation_bounded_with_receipt_for_actor_and_snapshot`, and invokes `emit_validation_timeout_json_if_applicable` in `run_validate_command_local` so `--format json` preserves pre-worker `self_heal` actions, worker `completed_actions`, and active gate telemetry while still exiting nonzero on `VALIDATE_TIMEOUT_OR_LOCK`.

## Durable Proof Evidence Persistence, Reconciliation, and Ancillary Cache Isolation (#2196)

- **Canonical two-surface authority in `decapod.db` with zero new databases (`src/decapod/core/proof.rs`, `src/decapod/core/events.rs`, `src/decapod/plugins/health.rs`)**:
  - Executed proof checks generate one stable `operation_id` (ULID) bound to `candidate_sha`, `proof_definition_digest` (domain-separated SHA-256 over authority + `ProofDef`), `authority`, `actor`, and `ts`, and record `event_type = "proof.executed"` in `events` (`stream = "verification"`, indexed via `subject_kind = "claim"`, `subject_id = claim_id` in `events::subject_for_stream`).
  - Authoritative health persistence (`health::record_observed_proof_with_operation_id`) executes inside one `DbBroker::with_transaction` (`proof_events` insert keyed by `operation_id` + `events::ASSURANCE` `health.proof.observed` append) followed by independent readback verification on a fresh pooled read connection. Same-`operation_id` identical replays return `ProofObservationWriteOutcome::AlreadyRecordedIdempotent`; payload mismatches fail closed with `PROOF_OBSERVATION_CONFLICT`.
  - Claim synchronization (`health::ensure_claim`) runs transactionally inside `DbBroker::with_transaction`, returning `ClaimSyncOutcome::Created` or `AlreadyExistsIdempotent` on exact `(subject, kind, provenance)` match and failing closed with `PROOF_CLAIM_CONFLICT`, `PROOF_CLAIM_INVALID`, `PolicyDenied`, or storage/IO errors otherwise.
- **Unreconciled-observation guard across all readiness consumers (`src/decapod/plugins/health.rs`, `src/decapod/core/obligation.rs`, `src/decapod/core/observability_projections/supervisory.rs`)**:
  - `health::find_unreconciled_proof_execution` joins `events` (`stream = 'verification'`, `event_type = 'proof.executed'`, `subject_kind = 'claim'`) against `proof_events` (`pe.event_id IS NULL`). `derive_claim_health_from_connection` (used by `health::get_health`, `obligation::derive_obligation_status`, `obligation::validate_obligation_graph`, `obligation::derive_completion_attempts`, and `validate::validate_obligations`), read-only `inspect_claim`, `get_autonomy_at`, and `supervisory.rs` all refuse to treat stale prior `proof_events` passes as `VERIFIED` / `Proven` while an unreconciled execution exists.
  - `proof::reconcile_proof_observations` replays unreconciled journal entries into `proof_events` + `assurance` in ascending `(seq, event_id)` order using the exact original `operation_id`, `ts`, `actor`, `candidate_sha`, and `proof_definition_digest` without rerunning commands or manufacturing new event IDs.
- **Ancillary `health_cache` degradation boundary (`src/decapod/plugins/health.rs`)**:
  - `health::get_health_with_projection_status` isolates `health_cache` writes from authoritative health derivation: if updating `health_cache` fails after authoritative evidence succeeds, it returns the authoritative `HealthState` with `projection_degradation = Some(HealthProjectionDegradation { projection: "health_cache", authoritative_complete: true, degraded: true, error: "HEALTH_CACHE_PROJECTION_DEGRADED: ..." })` without blocking `obligation::derive_obligation_status`.

## Bounded Read-Only Evidence Reference Resolution Architecture (#2127)

- **Strictly read-only multi-store resolver (`src/decapod/core/observability_projections/evidence_ref.rs`)**:
  - Reuses `capture_observation_with`, `open_sqlite_readonly` (`db_connect_readonly_bounded` with `AccessMode::ReadOnly` + `PRAGMA query_only = ON`), `load_raw_governance_json_readonly`, `read_source_anchor`, `validate_repo_bounded_path`, `is_secret_sensitive_path`, `run_git_readonly` (`GIT_OPTIONAL_LOCKS=0`, `--no-optional-locks`), and `redact_provenance_text` — preserving exact byte-identity on `.decapod/data/decapod.db`, `-wal`, `-shm`, and Git working-tree state.
  - Enforces a deterministic 7-step fail-closed admission pipeline in `resolve_single_ref`: (1) authority revocation and required-actor checks (`AUTHORITY_REVOKED`, `AUTHORITY_MISSING`), (2) supported local transport and remote-URI rejection (`UNSUPPORTED_TRANSPORT`, `UNSUPPORTED_REMOTE_URI`), (3) subject validation rejecting empty/NUL/control/traversal/SQLite-path inputs (`INVALID_REFERENCE`, `STORAGE_KEY_OR_PATH_DENIED`), (4) canonical `repo_id` and `tenant_id` isolation (`CROSS_SCOPE_DENIED`, `CROSS_TENANT_DENIED`), (5) read-only purpose allowlist (`PURPOSE_DENIED`), (6) logical `EvidenceRefKind` parsing and `allowed_kinds` gating (`UNSUPPORTED_KIND`, `KIND_NOT_AUTHORIZED`), and (7) kind-isolated dispatch with `ByteAccounting` (`full_source_bytes` vs compact `returned_bytes`), redacted excerpts, bounded authorized `related_refs`, and RFC3339/epoch TTL comparison (`parse_timestamp_epoch_secs`).
  - `resolve_historical_revision` inspects immutable `<commit>:.decapod/governance.json` and predecessor `<parent>:.decapod/governance.json` blobs via `git show` / `git rev-list --parents` / `git merge-base --is-ancestor` / `git rev-parse --is-shallow-repository` to report `governance_unchanged_from_predecessor`, `superseded_by_accepted_tip`, `REF_ADVANCED_SUPERSEDED`, and `REWRITTEN_REF_DETECTED` without requiring an active task or worktree.
- **Control-plane & logical contract reconciliation (`src/decapod/core/observability_projections/server.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`, `docs/datastore-v2/logical_contract_v1.json`)**:
  - Registers `observe.evidence_ref` across `ALLOWLISTED_OBSERVE_RPC_OPS`, `interop::RPC_OPS`, `static_capabilities()`, `lib.rs` read-only/sessionless/mandate allowlists, CLI `ObserveCommand::EvidenceRef`, and authenticated loopback HTTP (`GET /observe/v1/evidence-ref` + `POST /rpc/v1`), reconciling all 7 canonical SQLite tables read (`claims`, `proof_events`, `decisions`, `knowledge`, `nodes`, `node_edges`, `tasks`) and recomputing `logical_contract_v1.json` `inventory_digest` with zero new tables.

## Read-Only Evidence Projection Qualification for Exact Historical and Current Applicability (#2239)

- **In-place qualification of existing `decapod.observe.v1` projections (`src/decapod/core/observability_projections/qualification.rs`, `src/decapod/core/observability_projections.rs`)**:
  - Extends the 8 existing allowlisted `observe.*` projections (`ALLOWLISTED_OBSERVE_RPC_OPS`) without adding a second projection engine, new RPC operation, or new SQLite table, preserving 1-to-1 parity with `docs/datastore-v2/logical_contract_v1.json#read_side_observation_operations`.
  - Adds canonical `EndpointSemantics` (`qualification_schema_version = "decapod.observe-qualification.v1"`, `operation_id`, `entity_kind`, `scoped_entity_id`, `canonical_owner`, `authority_class`, `backend_profile`, `implicit_fallback_occurred`, `source_revision`, `observation_revision`) and `BoundedCoverage` (`scope`, `cursor_or_snapshot_id`, `returned`, `total`, `totals_semantics` = `exact` | `capped` | `unknown`, `has_more`, `partial_response`, typed `missing_fields`, `denial_reasons`, and `staleness_reasons`) across `specs.rs`, `timeline.rs`, `workspace.rs`, `validation_plan.rs`, `pr_manifest.rs`, `provenance.rs`, `telemetry.rs`, and `supervisory.rs`.
  - Separates 6 epistemic dispositions in `EvidenceDispositions` (`pass_result`, `proof`, `verified_completion`, `approval`, `publication`, `readiness`, plus `view_is_not_current_applicability: true`) and binds exact immutable receipt facts in `ExactReceiptBinding` (`ScopedEntityRef`, `repo_id`, `task_id`, `intent_id`, `obligation_ids`, `candidate_head_sha`, `candidate_tree_sha`, `base_commit_sha`, `policy_revision`, `policy_profile`, `custody_holder`, `lease_generation`, `grant_ref`, `execution_class`, `assurance_class`, `observed_at`, `recorded_at`, `historical_validity`, `current_applicability`, `publication_disposition`, `missing_binding_fields`, `retained_negative_findings`). Empty or absent `git_revision` stays `None` (never defaulted to current `HEAD`), and `"ok"` / `"pass"` / `"success"` strings without cryptographic integrity, non-zero pass count, zero failures, and exact commit binding emit `UNVERIFIED_SUCCESS_STRING_REJECTED`.
  - Preserves immutable historical evidence in `historical_receipts` from committed Git trees (`git show <subject_sha>:.decapod/governance.json`), current governance receipts whose commit differs from `HEAD`, and Local `events` (`stream = 'verification'`, `subject_kind = 'commit'`) so candidate A's historical verification remains inspectable after `HEAD` moves to B or after task retirement while current applicability for B evaluates as `historical_valid_not_currently_applicable`.
  - Emits collision-free `ScopedEntityRef` (`{repo_id}:{entity_kind}:{entity_id}`) and typed `TypedRelationshipEdge` paths across `intent -> obligation -> task -> custody -> effect -> proof` plus `advisory_context` with `join_is_not_authority: true`.
- **Zero implicit Cloud-to-Local SQLite fallback & fail-closed negotiation (`src/decapod/core/observability_projections/snapshot.rs`, `src/decapod/core/observability_projections/server.rs`)**:
  - `capture_mark`, `finalize_snapshot`, `read_tasks_readonly_for_backend`, and `load_qualification_db_state_readonly` check `[repo].backend` before touching SQLite: under `backend = "cloud"`, local `.decapod/data/decapod.db` is never opened (even if present on disk), `implicit_fallback_occurred` remains `false`, `CLOUD_DATASTORE_READBACK_UNAVAILABLE` is reported explicitly, and committed Git + `.decapod/governance.json` historical/current evidence remains readable.
  - `validate_requested_schema_version` rejects unsupported schema versions with `UNSUPPORTED_SCHEMA_VERSION`, and `resolve_and_validate_backend_profile` rejects mismatched `local`/`cloud` backend requests with `BACKEND_PROFILE_MISMATCH`.

## Indexed and Streamed Canonical Proof-History Storage & Evaluation (#2195)

- **Canonical `proof_events(claim_id)` index & transactional migration (`src/decapod/core/schemas.rs`, `src/decapod/core/migration.rs`, `docs/datastore-v2/logical_contract_v1.json`)**:
  - Declares `HEALTH_DB_SCHEMA_INDEX_PROOF_CLAIM` (`CREATE INDEX IF NOT EXISTS idx_proof_events_claim_id ON proof_events(claim_id)`) in `schemas.rs` and applies it in `initialize_health_db`, `record_observed_proof_for_actor`, and `initialize_single_datastore_schema`.
  - Adds migration `health.proof_events.claim_index.v001` (`sequence = 1400`, `min_version = "0.183.0"`) executing `CREATE INDEX IF NOT EXISTS` inside an explicit transaction and validating via `pragma_index_list` + `pragma_index_xinfo` that `idx_proof_events_claim_id` is non-unique, non-partial, and keyed solely on `claim_id` (`BINARY`, ascending), failing closed with `HEALTH_PROOF_INDEX_INVALID` on mismatched indexes while preserving all retained rows.
  - Reconciles `proof_events.indexes` and `supported_read_operations` (`health.inspect`, `health.list`, `health.autonomy`) in `docs/datastore-v2/logical_contract_v1.json` with recomputed canonical `inventory_digest`.
- **Single-pass streaming & non-N+1 proof evaluation (`src/decapod/core/dactyl_db.rs`, `src/decapod/plugins/health.rs`)**:
  - Adds `Statement::try_for_each_row` backed by `dactyl_db::LocalDriver::visit_rows` (returning `Err(Error::InvalidQuery)` if `!outcome.complete` and propagating decoding/transport errors immediately without allocating a `Vec<Row>`).
  - Replaces `Vec<ProofEvent>` materialization with a single-pass `ProofHistory` reducer preserving exact numeric epoch ordering (`proof_timestamp`), cross-claim and malformed-timestamp rejection, tied-failure dominance, unknown-result rejection, SLA overflow/negative checks, inclusive expiry across all tied passes, and bounded lexicographically smallest `INSPECTION_MAX_REFERENCES` (8) `proof_event_ids` without SQL `ORDER BY event_id` temp B-trees.
  - Eliminates N+1 queries in `get_all_health` by streaming `proof_events` once into per-claim `ProofHistory` accumulators (2 queries total instead of N+1) and streams `proof_events` via `SnapshotReader::visit` in `inspect_claim`, `list_health_bounded`, and `get_autonomy_at`.
  - Measured on a repeatable 600-claim / 89,875-event skewed fixture (one 15,000-event hot claim + 599×125 ordinary claims): query plan changes from `SCAN proof_events` to `SEARCH proof_events USING INDEX idx_proof_events_claim_id (claim_id=?)` with no temp B-tree; cold ordinary lookup drops from 4.92 ms to 0.53 ms (9.3×), warm ordinary median drops from 3.113 ms to 0.078 ms (39.9×), full 600-claim evaluation drops from 1,940.4 ms (unindexed N+1) to 49.6 ms (single-pass streaming, 39.1×), at +1.62 MiB DB storage (6.26 MiB → 7.88 MiB).

## Bounded Machine-Native Read-Only Claim Health Inspection Architecture (#2194)

- **Shared single-snapshot read-only primitives (`src/decapod/plugins/health.rs`)**:
  - Extracts `inspect_claim_json` / `inspect_claim_json_at` and `list_claims_json` / `list_claims_json_at` shared by both CLI (`run_health_inspection`) and RPC (`execute_health_inspection_rpc` / `run_health_inspection_rpc`).
  - Evaluates all claims inside one `DactylBridge::open_canonical(store_root, AccessMode::ReadOnly)` deferred read transaction (`bridge.inspect_snapshot`) against one `evaluated_at_epoch_s` clock per request, never querying or modifying `health_cache`, initializing tables, or acquiring write custody.
  - Supports deterministic `ORDER BY id` cursor pagination (`after`, `limit` `1..=64`) with SQL-pushed `kind`/`subject` filters and bounded `state` scan (`INSPECTION_MAX_SCAN_CLAIMS = 128`, `INSPECTION_MAX_PROOFS = 4096`, `INSPECTION_MAX_REFERENCES = 8`) emitting `truncated`, `scan_limited`, and forward-progress `next_after`.
- **Early pre-startup RPC dispatch & zero-drift registration (`src/decapod/lib.rs`, `src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs`)**:
  - Dispatches `health.inspect` and `health.list` in `lib.rs::run()` before startup migrations, session/presence writes, and worktree maintenance (covering `--op`, `--stdin`, and HTTP RPC `http_rpc_handler_with_limits` uniformly) as well as inside `dispatch_rpc_request_internal`.
  - Registers both operations with `read_only: true, session_required: false` in `core::interop::OP_META`/`RPC_OPS`, `core::rpc::generate_capabilities()`, `core::rpc::is_read_only_rpc_op()`, and `lib.rs` session/worktree/mandate allowlists, keeping `interop.drift.check` and `advertised_rpc_sessions_match_the_actual_entry_guards` drift-free.

## First-Class Headless Mode, Typed Escalation Envelopes & Durable Cold Resume (#2271)

- **Process-wide headless coordination (`src/decapod/core/headless.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  - Adds a thread-safe `AtomicBool` backing global `--headless` (`Cli.headless`) unified with truthy `DECAPOD_HEADLESS` via `core::headless::is_headless()`, replacing ad-hoc `std::env::var_os("DECAPOD_HEADLESS")` checks across `lib.rs`, `core/propodus.rs`, and `core/todo.rs` without unsafe `std::env::set_var` mutation in Rust 2024.
- **Deterministic typed escalation & P0 `#1949/#2294` hygiene barrier (`src/decapod/core/headless.rs`, `src/decapod/core/mentor/reflection.rs`, `src/decapod/core/mentor/reflection/escalation.rs`)**:
  - `build_headless_escalation` constructs `HeadlessEscalationEnvelope` (`schema = "decapod.headless-escalation.v1"`) with deterministic SHA-256 `decision_id` and `blocker_id`, durable `ResumeHandle` (`task_id`, `submission_id`, `expected_token`, `context_digest`, `custody_digest`, `round`, `remaining_rounds`, `plan_ref`), `EscalationSubject`, `RequiredAuthority` (`self_authorization_permitted = false`), and sanitized `human_action_required`.
  - `contains_cli_admin_noise` and `sanitize_human_text` strip any forbidden human-facing Decapod CLI commands, env vars (`DECAPOD_AGENT_ID`, `DECAPOD_SESSION_PASSWORD`, `DECAPOD_HEADLESS`), operator impersonation, or receipt-ID relay text and attest `contains_cli_admin_noise = false` across the serialized envelope.
  - `should_escalate_headless` triggers `DecapodError::DiagnosticExit(HEADLESS_ESCALATION_EXIT_CODE)` (`42`) across `govern plan reflect`, `infer orientation --reflection`, and `rpc --op mentor.obligations` only when headless mode is active and reflection reaches `Disposition::HumanDecision` or `Disposition::Blocked`.
- **Cold-process readback & authority-arrival continuation (`src/decapod/core/headless.rs::inspect_persisted_escalation`, `src/decapod/core/mentor/reflection/escalation.rs`)**:
  - Reads `.decapod/governance.json` without mutating state (`PlanCommand::Reflect { status: true, .. }` allowed read-only), checks live custody, governing context, live policy approval (`escalation::authority_snapshot`), and remaining plan human gates, and emits `HeadlessResumeStatus` (`decapod.headless-resume-status.v1`) classifying `pending`, `resolved`, `blocked`, `stale`, or `unavailable`.
  - Extends `escalation::assess` so a previously permitted `ReasonCode::ExistingHumanDependency` cleanly transitions to `Disposition::Proceed` (`ReasonCode::AuthorityAvailable`) once the governing human question or spec review gate is independently resolved, matching live policy approval resumption without weakening `hard_authority` or routine-question gates.

## Deterministic Single-Shot Lifecycle Boundary Composition (#2273)

- **Zero-policy-engine composition over existing kernel owners (`src/decapod/core/interop/native_boundary.rs`)**:
  - Extends `Boundary` on `decapod.native-boundary.v1` with `BeginRun`, `RecordEvidence`, and `Finalize`, reusing `KernelContext`, pinned `kernel_hash` integrity checks before and after execution, shared bounded deadline tracking (`remaining_timeout`), and `invoke_kernel` (which removes `DECAPOD_VALIDATE_SKIP_GIT_GATES` and `DECAPOD_VALIDATE_SKIP_TOOLING_GATES` so caller env vars cannot weaken delegated custody or validation gates).
  - `execute_begin_run` validates inputs (`validate_begin_run`, `normalize_host_administered_duties` against `ALLOWED_HOST_ADMINISTERED_DUTIES`), executes in-process `agent_eval::evaluate_prompt` first, halts immediately on `status != Allow` with `kernel_execution_blocked = Some(true)` and zero subprocess dispatch, and otherwise invokes `rpc --op agent.init` followed by `rpc --op context.resolve` with `ContextResolveParams { task_id, query, .. }`.
  - `execute_record_evidence` validates bounded, secret-free inputs (`bounded_repo_path`, `bounded_check_spec` via `trajectory::parse_check_spec`, `bounded_text`, `sha`, `MAX_BATCH_ITEMS = 64`) and delegates in one deterministic subprocess call to `decapod govern trajectory record` with `--modified-file`, `--check`, and `--evidence` tagged `host_reported_evidence; not independently verified completion`, never passing `--completion-claim` or `--bypass-validation`.
  - `execute_finalize` validates inputs (`validate_finalize`), optionally runs `govern artifacts checkpoint` and `govern trajectory status`, and conditionally delegates to `decapod validate --format json`. `evaluate_canonical_validation_truth` requires exit code `0`, non-partial scope (rejecting `ci_local`, `pre_build`, `project_prerequisites`), `status == "pass"`, `publication_ready == true`, `readiness.ready == true`, `readiness.proof_ready == true`, and empty `readiness.blockers` before setting `publication_ready = true`, and additionally requires `merge_authorized == true && forge_admitted == true` before setting `merge_authorized = true`.

## Repository-Owned Memoria Store, Standalone CLI Adapter, Ambient Learning, Epistemic Pipeline & Outcome Attribution (#2622, #2623, #2624, #2625, #2626, #2627)

- **LTAW redundant machinery deleted (`src/decapod/plugins/memoria_bridge.rs`, `ambient_learning.rs`, `knowledge_outcome.rs`)**:
  - Deleted the duplicate 256-byte binary `MemoriaDatagram` writer/encoder (`MemoriaDatagram::encode`, `append_frame_locked`, `datagrams.bin`/`aux.bin` writer, `recover_partial_tail` binary-log writer, `FLAG_*`, `DatagramKind`) and the non-portable `<data_root>/memoria_knowledge` storage location. Retained only a bounded read-only `LegacyBridge2608Reader` plus predecessor migration/rollback surfaces, explicitly scheduled for retirement after rollback qualification.
  - Deleted redundant host-file repair (`diagnose_host_integrations`, `repair_host_integration`, `revert_host_integration`) and synthetic session signal-policing (`detect_ambient_signals`) from `ambient_learning.rs`, and deleted the standalone JSONL telemetry store (`knowledge_outcome_observations.jsonl`) and synthetic trial theater from `knowledge_outcome.rs`, folding stage observations directly into `.decapod/memoria/events/`.
- **Checkout boundary resolver, canonical store & thin `memoria` CLI adapter (`src/decapod/plugins/memoria_bridge.rs`, `src/decapod/plugins/knowledge.rs`, `src/decapod/core/scaffold.rs`)**:
  - `resolve_project_memoria_root` resolves `<repository-root>/.decapod/memoria/` via `git rev-parse --show-toplevel` from nested directories and linked worktrees, derives a portable `git-root:<oid>` `repo_id`, and fails closed on bare/absent checkouts, path escapes, symlinks, nested `.git`, and ambient `~/.memoria` paths.
  - `RepoMemoriaStore` tracks `manifest.json`, `entries/<sha256>.json`, `events/<event_id>.json`, and `revocations/<sha256>.json` in project Git history while isolating disposable `writer.lock`, `index.json` (offline `rebuild_index`), `snapshots/`, `recovery/`, `cache/`, and non-Git-eligible `restricted/` entries under `.decapod/memoria/.local/` (gitignored via `DECAPOD_GITIGNORE_RULES`). `reconcile_branches` performs 3-way semantic reconciliation exposing conflicts and unioning revocations.
  - `MemoriaCliAdapter` resolves an installed outside-checkout `memoria` (`memoria-ai`) executable, verifies `memoria discover` (`version == 2`, `max_datagram_bytes == 256`), syncs public project entries to `refs/heads/memoria/decapod-project`, and reads external permitted advisory facts into `resolve_context`. Once authoritative, production `plugins/knowledge.rs` and `resolve_context` serve all reads, writes, search, decay, revocation, and promotion from `.decapod/memoria/` without reading or writing legacy SQLite `knowledge` tables.
- **Ambient orientation/claim wiring, 8 epistemic classes, 4 temporal axes, pre-ranking pipeline & per-item attribution (`src/decapod/plugins/ambient_learning.rs`, `src/decapod/plugins/knowledge_outcome.rs`, `src/decapod/core/context_capsule.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/entrypoint_integrity.rs`)**:
  - `OrientationPacket.knowledge` and `todo.rs::build_task_context` call `ambient_learning::resolve_orientation_knowledge`; `todo.rs` surfaces write failures instead of swallowing them with `let _ =`.
  - `resolve_ambient_knowledge` enforces strict pipeline order: degraded/opt-out check -> pre-ranking authorization & scope/exclusion filtering (zero hidden ID leaks in items, conflicts, or omissions) -> 4-axis temporal/expiry/revocation -> relevance, reconsideration & cycle-bounded `evaluate_dependency_graph` -> pre-truncation eligible conflict detection -> deterministic `(authority_rank, id)` ordering & tiny-budget packing/abstention (`abstained_tiny_budget`); `context_capsule::query_embedded_capsule_governed` likewise abstains on knowledge payload under tiny envelope budgets.
  - `entrypoint_integrity.rs` and `scaffold.rs` preserve user-authored prose between `<!-- decapod-user-authored-start -->` and `<!-- decapod-user-authored-end -->` across repeated `init`/upgrade while validating the Decapod-managed fingerprinted block strictly.
  - `knowledge_outcome::record_item_stage_observation` writes deduplicated `knowledge.stage_observation` events into `.decapod/memoria/events/`; `summarize_item_attribution` binds counts to `(item_id, current_revision)` and `evaluate_matched_replay` compares matched-commit `RecallDisabled`, `LegacySqliteRecall`, and `RepoMemoriaRecall` arms.

## External Workspace RPC, Interop Manifest, and Native Boundary Architecture (#2270)

- **RPC schemas & capability registration (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`)**: Adds `WorkspaceAttachParams { task_id, external_ref }` and `WorkspaceDetachParams {}` (both `#[serde(deny_unknown_fields)]`), adds `"workspace.attach"` and `"workspace.detach"` to `static_capabilities()`, registers both in `interop::rpc_catalog!` with `read_only = false, session_required = true`, and lists both as `optional_ops` of the `governed-task-execution` profile.
- **Dispatcher & guard parity (`src/decapod/lib.rs`)**: Wires `rpc_handlers::handle_workspace_attach` and `rpc_handlers::handle_workspace_detach` directly to `workspace::attach_external_workspace` and `workspace::detach_external_workspace`, adds both ops to `is_cloud_file_only_command`, `rpc_op_requires_worktree` exemptions (because attach runs before binding and detach validates worktree ownership directly), `rpc_op_skips_mandate_enforcement`, and preflight classification, while keeping them OUT of `rpc_op_bypasses_session` so dispatcher session enforcement matches `interop.drift.check` 1-to-1.
- **Native boundary adapter (`src/decapod/core/interop/native_boundary.rs`)**: Extends `Boundary` with `WorkspaceAttach { task_id, external_ref }` (`"workspace_attach"`) and `WorkspaceDetach` (`"workspace_detach"`), validating bounded secret-free labels before delegating directly to `decapod rpc --op workspace.{attach,detach}`.

## Forge-Agnostic Validation and Proof Carrier Contract (#2272)

- **Kernel carrier contract & source-of-truth Git acceptance (`src/decapod/core/proof_carrier.rs`, `src/decapod/core/proof.rs`)**:
  - Adds `[proof.carrier]` (`ProofCarrierConfig`, schema `decapod.proof-carrier.v1`) declaring explicit `ForgeKind` (`github`, `forgejo`, `gitea`, `gitlab`, `self_hosted_git`, `local_git`), `ProofExecutorKind` (`pinned_local_command`, `pinned_local_container`, `forgejo_actions`, `gitea_actions`, `gitlab_ci`, `custom_runner`), separated `GitAcceptancePolicy` (`target_ref`, `require_fast_forward`, `require_signed_commits`, `allowed_signers_path`, `allowed_signers`, `require_clean_tree`), optional `PinnedContainerExecutorSpec` (canonical external runtime + immutable `@sha256:<64 hex>` image digest + explicit network/read-only policy), and optional `ExternalRunnerSpec` (`runner_id`, HTTPS `endpoint_url`, accepted-base 32-byte Ed25519 `attestation_public_key_hex`, `required_checks`, `required_artifacts`, optional external `attestation_file`).
  - Separates source-of-truth Git acceptance (`verify_git_acceptance` -> `GitAcceptanceReceipt`, schema `decapod.git-acceptance.v1`) from forge PR/CI APIs: verifies canonical `refs/*` target format, clean worktree/index, `HEAD^{tree}` OID, fast-forward ancestry (`merge-base --is-ancestor`), and cryptographic SSH commit signatures (`git verify-commit`) against `allowed_signers` read strictly from `accepted_base_sha` (`git show <base>:<path>`), never from candidate HEAD.
  - Supports pluggable independent proof executors with `measure_pinned_container_runtime` (pre/post SHA-256 measurement of external OCI runtime and toolchain files, plus shell-free `build_container_args`) and `verify_external_carrier_proof` (Ed25519-authenticated `CarrierProofEnvelope`, schema `decapod.carrier-proof-envelope.v1`, strictly outside the checkout and git metadata, binding exact repository, branch, base, head, tree digest, optional plan digest, passing required checks, and `sha256:` artifacts).
- **Runtime, workspace, workflow discovery, and CI-scope integration (`src/decapod/core/validation_runtime.rs`, `src/decapod/core/validation_runtime/repository_host.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/init_reconciliation/mod.rs`, `src/decapod/validation_scope.rs`)**:
  - `validation_runtime::load_project` and `workspace::resolve_readiness_repository` enforce exact candidate-equals-accepted `[proof.carrier]` equality (`CARRIER_POLICY_NOT_ACCEPTED`), refuse strict `decapod.pr-readiness.v1` or Buildkite/GHA preflight conflicts, validate forge-remote compatibility, and expose declared self-hosted forges (`forgejo`, `gitea`, `gitlab`, `self_hosted_git`) on `ReadinessRepository.forge` under honest `DeliveryTier::GitPublished` with first-class `publication_ready = true` under `repo.pr-readiness.v1`.
  - `validation_runtime::run` persists `git-acceptance.json`, `carrier-container.json`, and `carrier-proof-verified.json` into the private evidence directory, performs pre/post TOCTOU re-verification (`GIT_ACCEPTANCE_DRIFT`, `CARRIER_CONTAINER_TOOLCHAIN_CHANGED`), and surfaces `ValidationReport.carrier` (`CarrierReadinessSummary`).
  - `init_reconciliation` discovers `.forgejo/{workflows,actions}` and `.gitea/{workflows,actions}` in `SOURCE_DIRECTORIES` / `is_workflow()`, and `ValidationScope::public_validate()` detects `FORGEJO_ACTIONS=true`, `GITEA_ACTIONS=true`, and `GITLAB_CI=true` as partial `ci_local` (`publication_ready = false`).

## Tiered `context.resolve` Projection Architecture (#2274)

- **Projection tier contract (`src/decapod/core/rpc.rs`)**: Introduces `ContextProjectionTier` (`Minimal`, `Standard` default, `Full`), adds optional `tier` and `host_administered_duties` to `ContextResolveParams` (automatically exposed to cooperative hosts via `core/interop/native_boundary.rs::Boundary::Context`), and adds additive `tier`, `omitted_sections`, `drill_down_ops`, and `runtime_administered_duties` to `ContextResolveResult`. Unknown tier strings fail closed during serde deserialization.
- **Deduplication and bounded-envelope projection (`src/decapod/lib.rs::handle_context_resolve`)**:
  - `Standard` (default when omitted) preserves existing 5-fragment default and complete result + `ContextCapsule` parity; `Full` scales the fragment limit up to `docs::MAX_CONTEXT_FRAGMENTS`.
  - `Minimal` bounds fragments to `params.limit.unwrap_or(1).min(2)` (and honors explicit `limit: 0` cleanly by clearing `fragments` and recording `"fragments"` in `omitted_sections`), clears duplicated `scoped_fragments` and bulky `local_project_specs` prose fields (keeping `canonical_paths` and `constitution_refs`), omits `authority_chain` only when `directives` is empty (always preserving active organization/project override provenance), reduces `ContextCapsule` to `security` only, and surfaces exact `omitted_sections` + canonical `drill_down_ops`.
  - Validates `host_administered_duties` fail-closed (max 32 bounded, non-empty, control-free, secret-free labels deduplicated into `runtime_administered_duties`) without altering `mandates`, `governed_plan`, or enforcement paths.

## Observation-Bound Conditional Mutation Architecture (#2126)

- **Shared typed conflict codec (`src/decapod/core/error.rs`)**: Adds `DecapodError::revision_conflict(resource_id, expected_revision, observed_revision, recovery_hint)` and `DecapodError::parse_revision_conflict_details(&str)` so CLI stderr and `lib.rs::classify_decapod_error_for_rpc` emit one canonical `REVISION_CONFLICT` format (`code: "revision_conflict"`, structured `details.{resource_id, expected_revision, observed_revision}`) mapped by `core::rpc::classify_failure` into `FailureClass::StaleState` (`stale_state_reread_required`, `retry_safe: false`) with read-first recovery operations (`todo.list` for `todo.*`, `store.query` for `store.*`).
- **Transactional SQLite CAS in `todo` (`src/decapod/core/todo.rs`)**:
  - `edit_task_with_expected_revision` reads `SELECT revision FROM tasks WHERE id = ?1` inside `with_task_journal`, fails closed with `REVISION_CONFLICT` on mismatch before any field update or event append, enforces `WHERE id = ? AND revision = ?`, and returns the incremented `revision` in both the `task.edit` event payload and JSON output (`edit_task` preserves `None` compatibility).
  - `comment_task_with_expected_revision` wraps `SELECT revision FROM tasks WHERE id = ?1` and `write_task_comment_event` in a single `broker.with_transaction` boundary (`comment_task` preserves `None` compatibility).
  - `update_status_with_verification` and `complete_task_for_actor` accept `caller_expected_revision: Option<i64>` checked first inside `with_task_journal` (including verification-proof revision alignment and `WHERE id = ?3 AND status = ?4 AND revision = ?5`), failing closed with `REVISION_CONFLICT` while preserving legacy `update_status` conflict-envelope behavior when omitted.
  - Cloud `run_cloud_todo_command_with_store` binds `validated = true` proof capture to the caller's explicit `expected_revision` and fails closed with `CLOUD_CONDITIONAL_REVISION_UNSUPPORTED` on unvalidated Cloud `todo done --expected-revision`.
- **Transactional SQLite CAS in `knowledge` (`src/decapod/plugins/knowledge.rs`, `src/decapod/core/cloud_context.rs`)**:
  - `add_scoped_knowledge_conditional` and `supersede_knowledge_conditional` validate `expected_supersedes_id` inside `broker.with_transaction` for both explicit `--supersedes` targets and `(merge_key, scope)` active lookups, enforce `WHERE id = ?1 AND status ...` SQL guards, and resolve the current active or superseding entry ID as `observed_revision` in `REVISION_CONFLICT` without mutating rows or appending `knowledge.before_correction`.

## Bounded Typed Evidence-Query Plans with Deterministic Execution and Replay (#2050)

- **Versioned allowlisted selection plan AST & semantic descriptors (`src/decapod/core/evidence_query.rs`, `src/decapod/core/mod.rs`)**: Introduces `EvidenceQueryPlan` (`schema_version = "decapod.evidence-query-plan.v1"`) with `#[serde(deny_unknown_fields)]` over existing authorized knowledge, source, constitution, and relationship projections without adding a second memory engine, vector search service, new database, or mandatory model call. Coordinates with `#2277`/`#2239` via versioned `SemanticEntityKind`, `SemanticRelationDescriptor` (`semantic_relation_descriptors()`), `RelationshipBasis`, `TraversalDirection`, and controlled vocabulary resolution (`resolve_controlled_symbol` under `EVIDENCE_TAXONOMY_REVISION = "decapod.semantic-taxonomy.v1"`), keeping unknown/ambiguous symbol codes and cross-namespace identities explicit rather than silently merging.
- **Deterministic read-only execution & snapshot/cursor replay (`execute_admitted_plan`, `compute_store_watermark_readonly`, `build_snapshot_revision`)**: Captures consistent read-only multi-store observations via `observability_projections::snapshot::capture_observation_with` and `open_sqlite_readonly` (`PRAGMA query_only = ON`), derives a domain-event/table `store_watermark` excluding operational `traces`/`broker` telemetry streams so repeated read-only RPC executions against an unchanged snapshot produce byte-identical ordered `EvidenceRecord` sets, `plan_digest`, `snapshot_revision`, `next_cursor`, and `result_digest`, and invalidates pinned snapshots or pagination cursors fail-closed (`EvidenceQueryStatus::ProjectionStale`) on any domain mutation, policy drift, or source edit.
- **Governed RPC integration (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/core/observability_projections/provenance.rs`, `src/decapod/lib.rs`)**: Exposes read-only, session-free `context.evidence.query` (`rpc_handlers::handle_context_evidence_query`) and optional `evidence_plan` / `evidence_query` on `context.resolve` (`handle_context_resolve`), preserving mandatory constitution rules and `MAX_CONTEXT_ENVELOPE_BYTES` enforcement.

## Required Detector Qualification, Observed Coverage Accounting, and Review-Finding Tracking (#2147)

- **Reusable detector qualification and scope-accounting core (`src/decapod/core/detector_qualification.rs`, `src/decapod/core/mod.rs`)**: Introduces schema `decapod.detector-qualification.v1` (`EvidenceClass`, `CandidateBinding`, `ScopeBucket`, `ScopeAccounting`, `DetectorExecutionOutcome`, `QualificationKey`, `QualificationControlReceipt`, `DetectorEvidenceRecord`, and `ReviewFindingLedger`). Reuses cached positive/clean control qualification receipts under `.decapod/data/detector-qualification-cache.json` strictly when `(detector_id, detector_version, ruleset_digest, coverage_mode_digest, binary_version)` match exactly, and invalidates stale acceptance on any candidate (`repository`, `base_revision`, `head_revision`, `tree_digest`, `configuration_digest`), detector-version, or ruleset change.
- **Qualified safety-critical detectors (`src/decapod/core/gatekeeper.rs`, `src/decapod/core/validation_runtime/publication_privacy.rs`)**:
  - `gatekeeper::run_gatekeeper_qualified` qualifies the real traversal/matching path (`gatekeeper.safety`) against runtime-assembled synthetic known-bad positive controls and a clean control in disposable fixtures, distinguishes checked, unchecked (`missing_file`, `misconfigured_root`, `non_file_path`, `unreadable_or_non_utf8`, `interrupted_execution`), excluded (`deleted_staged_file`, `non_code_not_executable`), and unknown units, and preserves backwards-compatible `run_gatekeeper`.
  - `publication_privacy::check` qualifies the real `check_patch_with_accounting`/`check_match` path (`validation.publication_privacy`) with synthetic positive, config self-definition exclusion, and clean controls, records commit/patch observed bytes and excluded lines without echoing deny-list literals, and distinguishes `NotApplicable` (empty configured ruleset) from `UnexpectedlyEmpty` or `Interrupted`.
- **Readiness gate and validation-plan integration (`src/decapod/core/validation_runtime.rs`, `src/decapod/core/validate.rs`, `src/decapod/core/observability_projections/validation_plan.rs`, `src/decapod/lib.rs`, `src/decapod/cli.rs`)**: Persists `detector-qualification.json` in the per-invocation private evidence directory alongside `observations.json` and `laya-readiness.json`, attaches deterministic `detector_evidence` to `ValidationReport`, enforces `ValidationReport::apply_detector_evidence` against `current.identity` before readiness completes, upgrades `validate_gatekeeper_gate` and `decapod govern gatekeeper check` to qualified runs, and auto-discovers applicable required detectors in `observe.validation_plan` (`detector_coverage`).

## Claim Convergence Accountability: Predeclared Criteria, Non-Coverage Disclosures, and Challenge-Correction-Retest Loop (#2036)

- **Versioned predeclared acceptance criteria on governed plans (`src/decapod/plan_governance.rs`, `src/decapod/core/obligation_ledger.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`)**: Extends `GovernedPlan` with additive optional fields `accepted_user_outcome`, `candidate_interpretation`, and `acceptance_criteria: Vec<AcceptanceCriterion>` (`CriterionAuthority`, `EvidenceProducerClass`, `CriterionRevision`) plus `declare_acceptance_criterion`, `record_criterion_proof`, `revise_acceptance_criterion`, and `validate_acceptance_criteria_if_applicable`. Terse plans with empty `acceptance_criteria` complete without extra ceremony; once criteria are declared, `PlanState::Done` requires fresh proof bound to the exact current `version`, discovery-driven revisions increment `version` with explicit `authority` and `impact` while moving prior proof references into `invalidated_proof_refs` and invalidating plan acceptance, and `merge_reconcile.rs` reconciles criteria cleanly by `criterion_id`.
- **Challenge -> evidence -> correction -> retest convergence on active claims (`src/decapod/core/governance_document.rs`)**: Extends `ActiveClaim` with additive optional fields (`accepted_user_outcome`, `derived_duties`, `candidate_interpretation`, `acceptance_criteria`, `criterion_authority`, `criterion_version`, `admissible_falsifiers`, `evidence_producer`, `candidate_revision`, `criteria_revisions`, `challenges`, `corrections`) and adds `record_claim_accountable`, `revise_claim_criteria`, `challenge_claim`, `resolve_claim_challenge_with_evidence`, `correct_and_retest_claim`, and `mark_claim_challenge_unresolved`. Re-calling `record_claim` preserves existing challenges, revisions, and corrections so paraphrasing cannot erase an open challenge.
- **Explicit check non-coverage and environmental assumption disclosures (`src/decapod/core/trajectory.rs`, `src/decapod/core/obligation_ledger.rs`, `src/decapod/core/observability_projections/validation_plan.rs`, `src/decapod/core/observability_projections.rs`)**: Adds `TrajectoryCheckDisclosure` on `TrajectoryArtifact`/`TrajectoryUpdate`, `CheckCoverageDisclosure` and `build_completion_report_4d_with_convergence` on `CompletionReport4D`, and `ExecutedCheckCoverageDisclosure` plus non-coverage/challenge fields on `PlannedCheckProjection`, `RequirementCoverageEntry`, and `ValidationPlanProjection`. Every projected check states both what obligations it supports and what material obligations or environmental assumptions it does not establish, separating blocking `mandatory_uncovered_obligations` and `open_claim_challenges` (`OverallReadinessVerdict::Blocked`) from informational `explicitly_out_of_scope_properties`.

## Owning-Boundary Defect Reconciliation, Dependent Proof Invalidation, and Governed Lifecycle Assessment (#2146)

- **Evidence-backed local vs structural defect dispositions (`src/decapod/core/obligation_ledger.rs`, `src/decapod/plan_governance.rs`, `src/decapod/core/trajectory.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`)**: Represents `DefectScopeDisposition` (`LocalImplementation`, `StructuralBoundary`, `AdvisoryObservation`) directly on existing governed obligations, `GovernedPlan.defect_dispositions`, and `TrajectoryArtifact.defect_dispositions` (with keyed 3-way merge via `merge_keyed_vec_3way` in `merge_reconcile.rs`) without introducing new agent roles, top-level CLI commands, or mandatory review stages. `evaluate_defect_reconciliation` keeps local implementation defects scoped inside existing custody without human escalation, routes structural boundary defects (`violated_requirement`, `affected_dependency`, `owning_boundary`, `authorized_owner`, `supporting_evidence`, `proposed_correction`, `unresolved_authority`, and `DefectImpactAssessment`) via self-contained `BoundaryHandoffPacket` records for independent owner continuation (`reconcile_owner_handoff`), and retains `AdvisoryObservation` records as non-blocking negative controls against unnecessary rewrites.
- **Deterministic dependent proof invalidation (`src/decapod/core/obligation_ledger.rs`, `src/decapod/core/trajectory.rs`)**: Extends `InvalidationReason` with `DependencyRevisionChanged`, `ObservationChanged`, `ContractOrSpecRevised`, and `OwningBoundaryDefectOpen`. `evaluate_dependent_proof_invalidation`, `apply_dependent_invalidation_to_ledger`, and `TrajectoryArtifact::evaluate_dependent_proofs` bind exact `(bound_revision, bound_digest)` dependencies across direct bindings and transitive obligation DAG edges, mark drifted/unsatisfied downstream proofs stale (`readiness_blocked = true`, refusing falsely green downstream proofs in `falsely_green_refused`), preserve historical evidence references, compute topological `rerun_order`, and keep unrelated still-applicable proofs `Satisfied`.
- **Governed lifecycle flag assessment & contradiction guards (`src/decapod/plan_governance.rs`, `src/decapod/core/obligation_ledger.rs`)**: Tightens `validate_phase_contract` to reject reachable contradictory/stuck phase combinations (simultaneous active phases, out-of-order phase activation with `PHASE_LIFECYCLE_CONTRADICTION`, and entered phases with unsatisfied entry gates with `PHASE_GATE_NOT_SATISFIED`) and blocks `PlanState::Done` on unreconciled blocking defects (`OPEN_BOUNDARY_DEFECT_UNRECONCILED`) while allowing advisory-only observations. Fixes `derive_obligation_ledger` so `AsyncEffectState::ObservedSucceeded` preserves `DerivedObligationStatus::HumanRequired` when `requires_human_authority && !evidence_passed`, and adds `assess_governed_plan_lifecycle_at` and `assess_obligation_lifecycle` to distinguish blocking contradictory/stuck states from legitimate delayed/interrupted transitions and advisory stylistic observations.

## Bounded Ambient Harness Git Config Admissibility and Hermetic Readiness Git Helpers (#2356)

- **Structured ambient `GIT_CONFIG_*` validation (`src/decapod/core/validation_history.rs`)**: Replaces single-variable rejection in `repository_identity` with vector-level `has_disallowed_ambient_git_overrides` backed by `parse_canonical_git_config_index` and `is_safe_ambient_git_config_entry`. Well-formed ambient `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_<i>` / `GIT_CONFIG_VALUE_<i>` sets (canonical decimal count `0..=32`, exact contiguous indices `0..count`, no duplicates or orphan entries) containing exclusively exact non-redirecting harness safety defaults (`safe.bareRepository=explicit`, `credential.interactive=never|false`, `core.fsmonitor=false`, `core.hooksPath=/dev/null`, `gc.auto=0`, `maintenance.auto=false`, `submodule.recurse=false`) pass alongside inert runner hardening (`GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`), while all repository redirects, `GIT_CONFIG_PARAMETERS`, malformed counts/indices, non-allowlisted keys, and unsafe values continue failing closed with `VALIDATION_HISTORY`.
- **Defense-in-depth scrubbing in workspace readiness Git helpers (`src/decapod/core/workspace.rs`)**: Introduces `scrub_ambient_git_overrides` and applies it to `is_bare_git_repository`, `accepted_base_project_config`, `git_remote_names`, and `git_remote_url` (alongside explicit `GIT_CONFIG_COUNT=0` in `read_git_remote_ref_line`), ensuring child `git` subprocesses run with `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_COUNT=0`, `GIT_OPTIONAL_LOCKS=0`, `GIT_NO_REPLACE_OBJECTS=1`, and `GIT_GRAFT_FILE=/dev/null` and cannot be redirected or broken by ambient harness settings such as `safe.bareRepository=explicit`.

## Native Local WebAuthn Ceremony, Pure-Rust COSE/CBOR Verifier, and `v2` Transition Receipts (#2294)

- **Core local approval subsystem (`src/decapod/core/local_approval.rs`, `src/decapod/core/mod.rs`)**:
  - Implements `PolicySignersStore` (`webauthn_keys: BTreeMap<String, WebAuthnSignerKey>` alongside backward-compatible Ed25519 `keys`), `WebAuthnSignedApproval` (`schema = "decapod.repository-policy-approval.v2"`), bounded pure-Rust CBOR/COSE P-256 parser `parse_webauthn_attestation_p256` (zero new crate dependencies; requires `UP=1`, `UV=1`, `AT=1`, `kty=2`, `alg=-7`, `crv=1`), and fail-closed `verify_webauthn_approval_record` (verifying `ring::signature::ECDSA_P256_SHA256_ASN1` over `authData || SHA-256(clientDataJSON)`, `rpIdHash == SHA-256("localhost")`, `UP=1 & UV=1`, `crossOrigin != true`, exact localhost `origin`, single-use `challenge_nonce`, exact `(scope, transition_id, base_sha, head_sha, tree_oid)`, bounded `<= 86_400s` TTL, and non-regressing `signCount`).
  - Runs an ephemeral, daemonless loopback server (`LocalApprovalSession` bound strictly to `127.0.0.1:<port>`) with strict `Host`, `Origin`, `Sec-Fetch-Site`, and constant-time `X-Decapod-Approval-Token` CSRF/DNS-rebinding guards, automatic headless/SSH detection (`should_auto_open_browser`), atomic mode-`0600` local signer persistence (blocked whenever `{base}:.decapod/repository-policy-signers.json` pins repository signers), and immediate socket teardown on approval, denial, or bounded timeout (`<= 600s`).
- **Receipt consumption & validation wiring (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/repository_profile.rs`, `src/decapod/plugins/policy.rs`)**:
  - `verify_signed`, `verify_signed_webauthn_subject`, and `verify_signed_receipt_input` dispatch both `v1` Ed25519 and `v2` WebAuthn receipts seamlessly; `evaluate_transition_approval` re-verifies stored `webauthn_user_verified_receipt` envelopes against exact `(base_sha, head_sha, tree_oid, scope, transition_id)` on every `decapod validate` call; and `PolicyCommand::Request` (`request_local_transition_approval_in_workspace`) executes under `basic` trust and persists through `persist_verified_transition_receipt`.

## Bounded Read-Only Local Contention Handling Across Governance & Post-CI Claim Readback (#2340)

- **Shared bounded read-only probe (`src/decapod/core/db.rs`)**: Introduces `LOCAL_READ_CONTENTION_CODE` (`"LOCAL_STORE_READ_CONTENTION"`), `DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT` (`2s`), `is_local_store_read_contention`, and `with_local_readonly_bounded`, which opens `db_connect_readonly_bounded` with `250ms` attempt caps and `25ms` backoff up to `2000ms`, verifies `storage_compaction::check_read_compatibility`, and returns a typed `LOCAL_STORE_READ_CONTENTION` diagnostic with actionable retry guidance instead of raw SQLite `Busy` or `BROKER_UNKNOWN`.
- **Zero spurious startup DDL/presence writes (`src/decapod/lib.rs`, `src/decapod/plugins/policy.rs`)**: Adds `"work-claim"` to `todo_argv_is_mutating`'s read-only allowlist, expands `is_workspace_file_operation` to include `PlanCommand::{Approve, CheckExecute, Status}`, `PolicyCommand::{Grant, Eval}`, `TodoCommand::{WorkClaim, ClaimStatus}`, `WorkspaceCommand::Publish`, and RPC `"policy.grant.explain"`, and moves `initialize_todo_db`/`initialize_policy_db` inside `if !observing` in `plugins/policy.rs`.
- **Read-only governance, grant & single-snapshot claim readback (`src/decapod/plan_governance.rs`, `src/decapod/core/effective_grant.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/authoring.rs`)**: Converts `ensure_execute_ready` (and `collect_unverified_done_todos`/`count_done_todos`), `evaluate_effective_grant` (Layers 3 & 4), `enforce_task_request_if_delegated`, `find_active_task_for_checkout`, `enforce_shared_resource_available`, `claim_status`, and `get_work_claim_local` (collapsed from 4 read-write `broker.with_conn` + `ensure_schema` calls to 1 read-only snapshot) to `with_local_readonly_bounded` without altering RBAC, custody, approval, or exact-HEAD publication semantics.

## Actor-Attributed Read-Only Health Autonomy Evaluation (#2193)

- **Read-only CLI routing & Cloud fail-closed guard (`src/decapod/plugins/health.rs`)**:
  - Includes `HealthCommand::Autonomy { .. }` in `HealthCommand::is_read_only_inspection()` so `decapod govern health autonomy` bypasses Local startup migrations/initialization via `run_health_inspection`, refuses Cloud profiles with `HEALTH_AUTONOMY_CLOUD_UNSUPPORTED` before opening SQLite, and evaluates Local datastores strictly through `DactylBridge::open_canonical(..., AccessMode::ReadOnly)`.
- **Canonical `events`-backed actor attribution with zero schema changes (`src/decapod/plugins/health.rs`, `src/decapod/core/proof.rs`)**:
  - Adds `health::record_observed_proof_for_actor(...)` (atomically inserting into `proof_events` and appending `events::ASSURANCE` `health.proof.observed` with `actor`, `provenance`, `scope`, `task_id`, `commit_sha`, and `proof_event_id`) and `health::revoke_actor_proof_evidence(...)` (`events::ASSURANCE` `health.proof.revoked`), reusing existing canonical tables without adding tables or a reputation service.
  - Wires `core::proof::run_proof_plan` to record real executed proofs via `record_observed_proof_for_actor(..., "observed_execution", ...)` while leaving manual `record_proof` unattributed so self-asserted entries never grant individual actor credit.
  - `get_autonomy` / `get_autonomy_at` joins `proof_events` against `health.proof.observed` and `health.proof.revoked`, excludes unattributed, foreign-actor, self-asserted, revoked, cross-scope, duplicate, and expired/stale events (recording explicit `ActorEvidenceUnqualifiedCounts`), and evaluates each attributed claim via canonical `evaluate_health`.

## Supervisory Re-entry Read-Only Projection and Semantic Read-Side Operation Catalog (#2053, #2054, #2277)

- **Strictly read-only multi-store capture (`src/decapod/core/observability_projections/supervisory.rs`, `src/decapod/core/observability_projections/snapshot.rs`)**:
  - Reuses `capture_observation_with` (double-read Git + governance + SQLite snapshot consistency check) and `pub(crate) fn open_sqlite_readonly` (`PRAGMA query_only = ON`, bounded lock timeout, zero datastore initialization or mutation).
  - Resolves explicit prior baselines (`baseline_ref`, `since_seq`, `since_revision`) read-only via `git rev-parse --verify <ref>^{commit}`, `git show <sha>:.decapod/governance.json`, and SQLite `events` min/max sequence bounds. Any missing ref, absent baseline governance JSON, event retention gap (`MIN(seq) > since_seq + 1`), forward `since_seq`, or concurrent snapshot inconsistency downgrades `baseline.completeness` to `partial` or `unavailable` and emits explicit `SupervisoryStatement` records under `epistemic_summary.unknowns`.
- **Anti-fabrication & epistemic separation (`SupervisoryReentryProjection`)**:
  - Material decision supersession and correction lineage reads strictly from explicit `node_edges` (`supersedes`, `replaces`, `invalidates`, `corrects`, `affects_obligation`, `governs`, `depends_on`), `decisions`, `nodes`, and `events` payloads. Matching names or identical timestamps never synthesize edges; unlinked decisions carry `"no_explicit_obligation_link_recorded"` in `known_unknowns`.
  - Proof applicability checks canonical `claims` + latest `proof_events` (including SLA expiry), `task_verification.verified_commit_sha` against current `HEAD`, `obligations.state_commit_root`, and `validation_receipt` integrity/staleness — explicitly ignoring advisory `health_cache`.
  - `deduplicate_and_sort_human_dependencies` enforces a final P0 `#1949/#2294` hygiene barrier (`is_routine_kernel_admin_or_cli_noise`) and deterministic ordering by `(class, subject_id, subject_revision, dependency_id)` with zero urgency or cognition scoring.
- **Logical contract Phase 2 reconciliation (`docs/datastore-v2/logical_contract_v1.json`, `tests/datastore_contract.rs`)**:
  - Introduces zero new SQLite tables, triggers, or kernel invariants. Registers `observe.supervisory` in `semantic.supported_read_operations` for its 11 canonical tables, adds the `supervisory_reentry_delta` canonical relationship path, adds top-level `read_side_observation_operations` (`decapod.read-side-observation-coverage.v1`) verified 1-to-1 against `ALLOWLISTED_OBSERVE_RPC_OPS`, and recomputes canonical `inventory_digest`.

## Verification-Source Classification, 5-Way Separated Receipt Consumption, and Privileged Session Guard (#1949, #2294)

- **Transitive verification-source classification & `non_verification_paths` (`src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_rules.rs`)**:
  - Splits `path_is_referenced_in_contract_text` (retaining strict bare ancestor directory matching for direct `accepted_commands`/`accepted_contract` CLI arguments) from `path_is_referenced_in_source_text` (requiring explicit path references or explicit `dir/*` / `dir/**` globs during transitive source inspection).
  - Restricts `same_dir_helper_referenced_in_text` to explicit `./<base>`, `/<base>` path prefixes, or line-level invocation/import/script-path context (`line_has_sibling_invocation_or_import_context`), ignoring bare quoted string literals in test fixtures.
  - Updates `collect_proof_relevant_blobs` to return `ProofRelevantBlobs { paths, transitive_sources, referrers }`: `ci_only = true` workflows stay in `paths` (so editing the workflow itself still fails closed) without expanding their bodies into `transitive_sources`.
  - Adds optional `RepositoryContract.non_verification_paths: Vec<String>` (omitted from `command_contract_digest` when empty for 100% backward compatibility, preserved strictly across `preserve_accepted`, validated against `.decapod/`, workflow, and command/execution overlaps in `validate_non_verification_paths`, and read strictly from `accepted_contract` on base).
  - Adds `qualifies_candidate_self_version_bump_transition` alongside `qualifies_release_only_inventory_transition` in `verify_accepted_transition` (serving both local and `ci_local` validation): qualifies candidate PRs whose sole changed inventory files are a pure self-version SemVer bump in `Cargo.toml` (`[package].version` or `[workspace.package].version`) + matching local-package-only `Cargo.lock` entries (or `package.json` + `package-lock.json` root version) with unchanged `reviewed_commands_digest`, failing closed on any dependency, feature, build-script, external lockfile crate, or workflow mutation.
  - Exposes `classify_proof_relevant_changed_paths` -> `Vec<ProofRelevantChangedPath>` into both `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` error text and `PolicyTransitionDiagnostic.proof_relevant_changed_paths`.
- **Agent-executed receipt consumption & Cloud auto-discovery (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/plugins/policy.rs`, `src/decapod/core/events.rs`)**:
  - Routes `policy.transition.consume_receipt` to `control.mutate` (`basic` trust) while keeping `policy.control` (`policy.approve`, `policy.revoke`, `policy.riskmap`) strictly `core`-trust.
  - Verifies receipts fail-closed BEFORE persistence (`verify_signed_receipt_input`, `verify_github_pr_review_payload` / `verify_github_pr_review`, `verify_cloud_receipt`), checks for prior revocation of exact `receipt_digest` (`POLICY_APPROVAL_RECEIPT_REVOKED`), and atomically persists both `approvals` (recording `human_decision_maker` in `actor`) and a 5-way separated `ConsumedTransitionReceipt` event in `events` (`stream = events::ASSURANCE`, `subject_kind = "policy_transition"`, `subject_id = transition_id`, `event_type = "policy.transition.receipt_consumed"`).
  - `evaluate_transition_approval` re-verifies consumed receipts against exact `(base_sha, head_sha, tree_oid, transition_id)` (including cryptographic Ed25519 re-verification against `{base}:.decapod/repository-policy-signers.json` or non-CI `~/.config/decapod/maintainer-signers.json`), and in Cloud mode automatically queries `propodus_governance_v1` `action="resolve_live_decision"` with graceful fallback when unavailable/unsupported.
- **Privileged session auto-acquire guard (`src/decapod/lib.rs`)**: `is_privileged_session_identity` identifies `operator`, `decapod`, `cli`, and any `agents` row with `trust_level > "basic"`, forcing `strict_no_auto = true` and failing closed with `PRIVILEGED_SESSION_AUTO_ACQUIRE_DENIED` in `ensure_session_valid_in_dir` and `auto_acquire_session_with_cache` while keeping `basic`-trust automatic session acquisition intact.

An unreadable or unrecognized policy datastore also prevents automatic session issuance. Existing sessions can still authenticate independently, and an ordinary agent can bootstrap a fresh Local store. Local validation rechecks the bound GitHub review or Cloud decision before admitting a consumed receipt.

## Explicit actor threading for native workspace status, mandate evaluation & supervised validation workers (#2236)

- **Workspace status & authoring custody (`src/decapod/core/workspace.rs`)**: Reuses `pub fn get_workspace_status_for_actor(invocation_dir, agent_id)` (threading `agent_id` into `todo::check_authoring` and `resolve_workspace_credentials_report`) while keeping `get_workspace_status(invocation_dir)` as the CLI compatibility wrapper over `crate::current_agent_id()`. Threads explicit `agent_id` through `initialize_workbranch_governance_with_task`, `attach_external_workspace`, `ensure_workspace`, `ensure_cloud_workspace`, `publish_workspace_with_options`, `verify_readiness_transport_prerequisites_for_agent`, and `verify_current_publication_prerequisites_for_agent`.
- **Mandate evaluation, validation context & task lease checks (`src/decapod/core/validate.rs`, `src/decapod/core/validation_history.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/broker.rs`)**: Reuses `evaluate_mandates_for_agent` with `get_workspace_status_for_actor`, adds `run_validation_for_actor` (binding `ValidationContext.actor_id` across every workspace/cloud gate), `capture_task_binding_with_budget_for_actor`, `ensure_validation_lease_ttl_for_actor`, `add_task_for_actor`, and `DbBroker::with_caller_agent_id`.
- **Native RPC dispatch & supervised worker supervision (`src/decapod/lib.rs`)**: Threads `cancelled: Option<&AtomicBool>` into `RpcCtx`, `run_validation_in_process_for_library` (executing `validate::run_validation_for_actor` in-process for native callers without ambient `DECAPOD_AGENT_ID` lookup), and `supervise_piped_child_with_cancellation`; adds `allow_cli_worker_exec` to `ReadinessInvocation`; threads explicit request actors through `handle_workspace_status`, `handle_agent_init`, `handle_agent_registry_query`, `handle_todo_add`, `handle_store_upsert`, `finalize_workbranch_readiness`, `enforce_worktree_requirement_for_rpc_in_dir`, and `dispatch_rpc_request_internal`; and isolates CLI `__project-check-worker` via `build_validation_worker_command` with fail-closed `VALIDATE_WORKER_UNSUPPORTED_PROFILE` when `allow_cli_worker_exec == false`.

## Unified workspace resource ledger, Dactyl 0.25.0 drivers, Propodus #299 retirement, physical storage accounting, and capacity admission (#2034, #2035, #2072, #2161)

- **Managed resource ledger & Dactyl 0.25.0 cleanup receipts (`src/decapod/core/workspace_ledger.rs`, `src/decapod/core/workspace_lifecycle.rs`)**: Persists `ManagedResourceRecord` entries with `resource_id`, `invocation_id`, monotonic `generation` fencing, `ManagedResourceKind`, `IsolationMode`, `(device, inode, created_nanos, xattr_nonce)` identity, `ResourceOwner`, `ManagedResourceState` (`Active -> MergedObserved -> CustodyReconciled -> ReclaimEligible -> Reclaimed`, plus `Blocked` and `LegacyUnverified`), `MergeEvidence` (carrying `forge_observation_digest`), and immutable `ReclaimReceipt` carrying a privacy-sanitized, digest-bound `dactyl_db::CleanupEffectReceipt` and Propodus-compatible `sanitized_summary` (zero raw host paths, prompts, or secrets). Local mode persists via `events::WORKSPACE_LIFECYCLE`; Cloud mode persists under `<machine_config_dir>/cloud-workspaces/<repo_hash>/ledger/` with zero shadow SQLite DB. Registration occurs at `workspace.rs::create_worktree`, `workspace.rs::build_workspace_image`, `plugins/container.rs::prepare_workspace_clone`, `plugins/container.rs` container launch, and `validation_runtime/rust_worker.rs` (`BuildScratch(ToolKind::Cargo)` stamping `.dactyl-ownership.json` via `dactyl_db::write_scratch_ownership_sidecar` plus RAII `BuildScratchCleanupGuard`).
- **Workspace reclamation and Cloud retirement**. The GC evaluates stored directory and lease identity before considering a checkout. Linked worktree pruning retains the accepted ownership path. Standalone clones require an authenticated GitHub observation tied to their source repository, head commit, target branch, and merge commit. The controller preserves Dactyl cleanup and Propodus retirement receipts.
- **Physical byte accounting & reproducibility classification (`src/decapod/core/workspace_storage.rs`)**: Computes allocated bytes via `MetadataExt::blocks() * 512` with `(st_dev, st_ino)` hardlink deduplication and `follow_links(false)`, separates `apparent_bytes`, `physical_bytes`, `shared_cow_bytes`, and `hardlink_deduped_bytes`, attributes storage across all nine #2035 categories (`git_packs`, `tracked_checkout`, `reproducible_build_outputs`, `ignored_nonreproducible`, `model_assets`, `evidence`, `decapod_state`, `shared_caches`, `container_runtime`), and cross-references `git ls-files -z` so tracked files (`dist/`, etc.) never classify as reproducible caches while protecting signing keys, offline models, durable evidence, and `.decapod/data/`.
- **Capacity budgets, committed-base disk floor, bounded-GC outcome attribution & isolation selection (`src/decapod/core/workspace_capacity.rs`, `src/decapod/cli.rs`, `#2319`)**: Preserves PR #2161's committed-base `workspace.min_free_bytes` check (`history_git` on `{base_commit}:.decapod/config.toml`) and PR #2329's default host reserve across both `create_worktree` and `prepare_workspace_clone`, adds `soft_free_bytes`, `repo_budget_bytes`, `workstream_budget_bytes`, `max_concurrent_workspaces`, `isolation_mode`, `gc_debounce_seconds`, and `override_authority`, runs bounded #2034 GC once on capacity pressure via `admit_new_workspace` / `admit_new_workspace_with_gc`, captures the full `Result<GcReport, DecapodError>` instead of discarding errors or budget exhaustion, classifies `AdmissionGcOutcome` (`not_invoked`, `debounced`, `budget_exhausted`, `no_eligible_work`, `reclaimed`, `error`) and `AdmissionRetryDisposition` (`retry_after_gc_budget_exhausted`, `retry_after_gc_error`, `retry_after_gc_debounced`, `retry_after_partial_reclamation`, `manual_action_required`, `reconcile_accepted_checkout`) into `AdmissionDiagnostics` (`WORKSPACE_CAPACITY_EXCEEDED` / `WORKSPACE_DISK_SPACE_LOW`) and `AdmissionDecision`, and selects safe COW reflink (`cp -cR` / `cp --reflink=always`) or isolated `--no-local` clones and CI/model-preserving sparse worktrees without mutable hardlink aliasing.

## Separation of policy approval executing principal, human attribution, and operator recovery context (#2255, #2256)

- **Executing principal vs `--actor` human attribution (`src/decapod/plugins/policy.rs`)**: Introduces `approve_action_as`, `approve_action_as_with_expiry`, and `revoke_approval_as`, and updates `run_policy_cli_as` (`PolicyCommand::Approve` and `PolicyCommand::Revoke`) so `DbBroker::with_conn` authorizes and logs broker writes strictly under the authenticated executing `caller` (`executing_principal`), while `approvals.actor` persists the human approver attribution supplied via `--actor` (`approved_by`). Preserves `approve_action`, `approve_action_with_expiry`, and `revoke_approval` wrappers for existing direct Rust callers.
- **Operator identity context across human-authorization recovery surfaces (`src/decapod/plugins/policy.rs`, `src/decapod/core/validation_rules.rs`, `src/decapod/core/recovery_plan.rs`, `docs/agent/{repository-readiness,config-schema,error-recovery}.md`)**: Updates `PolicyCommand::Eval` approval hints, `policy.control` `PolicyDenied` messages, `decapod.policy.accepted_repository_contract` remediation steps, `RecoveryCandidateOp` for `govern.policy.approve` (`required_params` includes `operator_identity` and `actor`), and embedded agent documentation to explicitly state the required core-trust operator identity context (`DECAPOD_AGENT_ID=operator`) distinct from `--actor <maintainer>` attribution while keeping `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` error strings free of agent-runnable `decapod govern policy approve` instructions.

## Distinct Cloud `native_task_version` vs `task_revision` custody counters (#2235, Darkmatter #54)

- **Independent Propodus counter separation (`src/decapod/core/cloud_workspace.rs`)**: Propodus tracks native hosted task row versions (`task.version` / `native_task_version`, `1` on `todo add`, `2` on `todo claim`) separately from custody fence revisions (`task.revision` / `fence.task_revision`, `0` initially, `1` on first `custody_bind`).
  - `custody_bind_or_reconcile` Case 2 compares `existing.native_task_version` exclusively against `params.native_task_version` (never against `task_rev`), then calls `custody_get` with `(task_rev, fencing_gen)` and checks the returned `live` receipt matches `(task_rev, fencing_gen)`.
  - `verify_live_cloud_authoring_binding` verifies the live fence via `custody_get` (and defense-in-depth equality on `live.task_revision` and `live.fencing_generation`) and compares `i64::from(hosted.version)` against `record.native_task_version` rather than `task_rev`, keeping first-bound Cloud worktrees (`native_task_version = 2`, `task_revision = 1`) valid while continuing to fail closed on genuine task-version or fence drift.

## Legacy `repo.pr-readiness.v1` bootstrap & UUID-routed Cloud DPoP custody (#2231, #2037)

- **Legacy contract transition path (`src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_rules.rs`)**: `verify_accepted_transition` adds a narrowly scoped branch when `accepted_contract` is `None` and `accepted_profile.id == "repo.pr-readiness.v1"`. `preserve_legacy_accepted_commands` verifies non-empty accepted commands, rejects `canonical_local_target = true`, validates `command_contract_digest`, enforces `required = true` and valid `RepositoryExecution` + `SourceCoverage` on every preserved accepted command, computes `legacy_accepted_commands_digest`, binds `repo_policy_transition_id`, and requires `evaluate_transition_approval` (shared with normal transitions). `transition_id_from_config` and `decapod.policy.accepted_repository_contract` emit the same deterministic `transition_id`.
- **Routed Cloud custody, signer scope & container relay isolation (`src/decapod/core/cloud_workspace.rs`, `src/decapod/core/container_signer.rs`, `src/decapod/plugins/container.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_session.rs`)**: `run_with_hosted_todo_store` builds `BackendRoute::cloud(routed.clone(), connector.origin())` directly from `connect_control` so `DactylBridge::from_storage_context` locates the DPoP signer under the routed project scope. `CloudCustodyRecord`, `CloudCustodyBindParams`, `ContainerRelayRequest`, `RelayProofControlTransport`, and `HostCloudRelayHandler` bind BOTH `project_id` (`<org-uuid>/<project-uuid>`) and checkout `repository` (`DECAPOD_CLOUD_REPOSITORY`); `verify_container_relay_authoring` and `HostCloudRelayHandler::validate_request_scope` enforce exact dual binding on both container and host sides; `verify_live_cloud_authoring_binding` enforces `record.repository`, live `routed == record.project_id`, and `hosted.repo_id == routed.canonical_name`; `LiveHostCloudRelayExecutor` checks `expected_project_id`; `plugins/container.rs` binds `ContainerSignerPolicy`, `DeviceKeyStore`, and `DECAPOD_CONTAINER_SIGNER_REPO` strictly to `record.project_id` after verifying `record.repository`; `workspace.rs` preserves fail-closed container relay authoring without requiring host sessions inside containers; and `cloud_client::{status, status_live, devices}` inspect strictly the single active routed or slug scope via `SessionGuard::device_session_repository` without cross-scope fallback or mixing.

## Non-interactive headless session governance and forge-independent three-tier delivery (#2216)

- **Headless session acquisition, renewal & governance-root scoping (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`)**:
  - `SessionCommand::Acquire` adds `--password-stdin`, `--password-file <path>`, and `--format json` (suppressing plaintext secrets from stdout/JSON and writing mode-`0600` files atomically via `write_secret_file_atomic`); `SessionCommand::Renew` adds authenticated TTL renewal and atomic `--rotate` (`renew_agent_session_core`) that fails closed with `INVALID_SESSION` / `SESSION_EXPIRED` / `SESSION_REVOKED` / `SESSION_REQUIRED` and never silently creates or replaces a session.
  - `ensure_session_valid_in_dir` enforces `DECAPOD_SESSION_NO_AUTO_ACQUIRE=1` (alongside `allow_process_session_cache == false`) so headless workers fail closed instead of calling `auto_acquire_session_with_cache`, and `session_storage_dirs` resolves canonical `find_governance_root(project_root)` ahead of linked worktree roots so sessions acquired in the repository root remain visible across managed `.decapod/workspaces/*` checkouts.
  - RPC wires `session.acquire` (`session_required = false`) and `session.renew` (`session_required = true`, always disallowing auto-acquire) in `interop::RPC_OPS`, `rpc::static_capabilities`, and `lib.rs` dispatch, while rejecting secret fields passed via `--params` CLI argv.
- **Three-tier forge-independent delivery qualification (`src/decapod/core/workspace.rs`, `src/decapod/core/validation_runtime/repository_host.rs`, `src/decapod/core/validation_history.rs`, `src/decapod/core/validate.rs`)**:
  - Introduces `workspace::DeliveryTier` (`local_verified`, `git_published`, `forge_admitted`) on `ReadinessRepository`, `PublishResult`, `WorkspacePublishResult`, and `decapod validate --format json` output, keeping `git_published` and `forge_admitted` strictly separate.
  - `resolve_readiness_repository` and `resolve_publish_remote` admit non-GitHub network remotes and explicitly accepted bare local Git delivery remotes (`repo.allow_local_git_delivery_remote = true`, optional `repo.delivery_remote_url`) exclusively under accepted `repo.pr-readiness.v1` local proof (`git-remote:<sha256>`, `forge = None`, `delivery_tier = GitPublished`), while keeping `decapod.pr-readiness.v1` and remote CI preflights strictly bound to reviewed forge adapters and rejecting non-bare worktree parents or candidate-only opt-in.
  - `RepositoryHost::git_remote` and `validation_history::accepted_target_for_repository` perform bounded `read_git_remote_ref_line` (`git ls-remote`) accepted-target verification without requiring `gh`, and `validate_git_push_pr_gate` restricts `check_gh_pr_exists` to GitHub remotes while enforcing live remote ref readback and `verify_trajectory_binding_for_readiness` for non-GitHub remotes.

## Managed resource claim diagnostics

The managed task claim reads named resource availability through the
existing repository-scoped control transport. Its typed result passes
through the TODO store to the CLI and RPC. The native write transaction
remains authoritative for acquisition.

## Bounded executable concurrency qualification model (#2174)

- **Code-connected state machine (`tests/concurrency_state_machine_2174.rs`)**: Models the composed repository-scoped lifecycle across concurrent clients (`ClientA`, `ClientB`) and concurrent collectors (`CollectorA`, `CollectorB`) with 18 explicit transitions mapped 1-to-1 in `MODEL_SOURCE_MAPPING` to `src/decapod/core/group_broker.rs` (`dedupe_lookup`, `dedupe_store`, `BROKER_UNKNOWN`, `BROKER_DEDUPE_PAYLOAD_MISMATCH`), `src/decapod/core/todo.rs` (`claim_task_with_lease`, `renew_claim_lease`, `yield_claim_lease`, `update_status`, `get_task`), `src/decapod/core/fleet_coord.rs` (`lease_state`, `lease_allows_reclaim`), `src/decapod/core/workspace_lifecycle.rs` (`OwnedWorkspace::verify`), and `src/decapod/core/workspace.rs` (`prune_workspaces_report`).
- **Abstraction boundaries & zero runtime overhead**: The explorer runs strictly inside `cargo test` with zero new external dependencies, zero background daemons, and zero runtime overhead for CLI/RPC paths. Discrete logical epochs approximate lease expiry, finite deduplication TTLs, and evidence retention windows; real wall-clock expiry, SQLite transactions, and filesystem inode verification are tested separately by the production-linked Rust/SQLite regression tests in the same suite.

## Bounded streaming Git blob preparation (`native_proof`)

`BoundedCommand::bounded_stream_stdout` in `src/decapod/core/bounded_process.rs`
streams child stdout in bounded 64 KiB chunks under `StreamLimits` (`chunk_bytes`,
`max_stdout_bytes`, `max_stderr_bytes`) while draining stderr in parallel and
requiring true `StreamDrain::Eof` on process exit. `Budget::git_stream_stdout` in
`src/decapod/core/native_proof.rs` applies the shared IO byte budget and
cancellation handle to streaming Git reads. In
`src/decapod/core/native_proof/snapshot.rs`, `prepare_snapshot()` streams
`git cat-file blob` through `SecretStreamScanner` (keeping at most 64 KiB plus a
256-byte overlap carry buffer) for staged sensitivity scans and staged blob
imports, flushes staged output, and verifies each imported blob's `hash-object`
OID so legitimate blobs larger than `git_output_limit` stay within O(64 KiB)
in-memory bounds.

## Checkout-Scoped Cloud Cutover Resolution and Custody Isolation (#2176)

- **Effective Cloud config vs custody store keys (`src/decapod/core/cloud_workspace.rs`, `src/decapod/core/authoring.rs`, `src/decapod/core/todo.rs`, `src/decapod/plan_governance.rs`)**: `admit_cloud_checkout`, `check_cloud_authoring`, `hosted_tasks_for_governance_seed`, `check_cloud_resource_conflicts`, `authoring::check_authoring`, `authoring::release_authoring_binding`, hosted `todo` lease control operations, and `plan_governance` resolve backend selection and control transport from `resolve_cloud_config_root(main_root, checkout_root)` while keeping machine-private `CloudCustodyStore` records keyed on `(main_root, worktree_path)` so custody persists cleanly across the cutover PR and after merge to `main`.
- **Cloud lifecycle and validation routing (`src/decapod/core/workspace.rs`, `src/decapod/core/workspace_lifecycle.rs`, `src/decapod/core/validate.rs`)**: `workspace_lifecycle::is_cloud_workspace_target` and `reserve_with_backend` route Cloud cutover and Cloud-base worktree lifecycle locks/receipts to machine-private `cloud_lifecycle_dir` without opening `main_root/.decapod/data/decapod.db`. `run_validation` computes `is_cloud_backend` from both `store.root` and `working_root` and threads it through SQLite-only validation gates so a Cloud cutover worktree never opens or mutates historical SQLite files while `gate.todo.active_task` validates hosted tasks against `resolve_cloud_config_root`.

Capacity admission uses the exact selected committed Cloud revision. Inventory reads the machine-private Cloud resource ledger, including when the canonical checkout still selects Local. Reclamation stays within that accepted backend's authority.

## Nested checkout admission (#2122)

`get_workspace_status` in `src/decapod/core/workspace.rs` identifies the
nearest Git checkout containing the invocation directory. The command
guards in `src/decapod/lib.rs` use the observed worktree root for the
registered authoring binding, whether the caller starts there or in a child.

## Immutable checkpoint trailers (#2057)

The checkpoint producer in `governance_document/checkpoint_history.rs` binds
the staged material tree and canonical journal inputs to the first parent,
workstream, and subject. The shared history verifier reads the trailer from
the committed Git object, recomputes those inputs, and requires exactly one
changed material path.

## Measure worktree headroom before allocation (#2035)

In `src/decapod/core/workspace.rs`, `create_worktree` checks the filesystem
that holds the worktree directory immediately before reservation and checkout.
The exact Git base for the new worktree supplies the floor. The reading measures
available bytes at that time, without reserving space.

## Security lifecycle integration and Dactyl `0.23.0` receipt transport (#2145, #2031, #2032, #2047)

- **Accepted policy derivation (`src/decapod/cli.rs`, `src/decapod/core/action_admission.rs`)**: `DecapodProjectConfig.security` (`SecurityConfig` / `SecurityEnforcementProfile`: `cooperative`, `host_mediated`, `oci_confined`) is loaded from accepted base `.decapod/config.toml` via `resolve_effective_security_project_config` rather than untrusted candidate edits. `derive_kernel_boundary_policy` binds accepted `protected_paths`, `allowed_write_subpaths`, `allowed_egress_hosts`, `require_forge_protection`, and `minimum_boundary_qualification`, refusing silent profile downgrade from `oci_confined` to `host_mediated` or `cooperative`.
- **Non-bypassable validation & publication gates (`src/decapod/core/validate.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/core/workspace.rs`, `src/decapod/lib.rs`)**: `verify_security_readiness_for_candidate` runs across local validation (`validate_security_admission_gate`), remote-preflight readiness (`validation_runtime::validate`), CLI pre-dispatch (`run_validate_command`), and `publish_workspace_with_options`, dispatching backend-aware evidence reads (`load_local_security_evidence` for Local `.decapod/data/decapod.db`; `load_cloud_security_evidence` for Cloud checkouts including Local-to-Cloud cutover worktrees over `DactylBridge::from_connector_and_context` + `DactylBridge::stream_action_receipts` / `dactyl_receipt_stream_v1` via non-interactive `cloud_client::connect_existing_read_only`, without opening retained repository SQLite), enforcing `check_security_policy_candidate_downgrade`, rejecting `FORBIDDEN_DOWNGRADE_ENV_FLAGS`, and binding `evaluate_four_question_audit`.
- **Authoritative Cloud security evidence stream (`src/decapod/core/action_admission.rs`, `src/decapod/core/dactyl.rs`, `src/decapod/core/cloud_client.rs`, `tests/cloud_security_evidence_2179.rs`)**: Cloud security readiness streams bounded, hash-chain-verified pages from `action_receipt_stream_id(org_id, repo_id)` (`action-receipts:<org>/<repo>`), decoding typed `CloudSecurityEvidencePayload` records (`ActionAdmission`, `ExecutionClaim`, `ExecutionWitness`, `ReconcileReceipt`, `FlowTaint`) while enforcing witness digest verification (`compute_kernel_execution_witness_digest`), envelope-status consistency, and fail-closed refusal (`SECURITY_CLOUD_EVIDENCE_UNAVAILABLE` when required Cloud evidence cannot be loaded or fails chain verification; `SECURITY_ADVERSE_RECEIPT` and `SECURITY_UNRECONCILED_EXECUTION` for adverse/unresolved Cloud envelopes) without discarding Local evidence or manufacturing positive proof.
- **Cross-agent continuation, task-scoped flow taint & Dactyl receipt transport**: `admit_action_authoritative` persists durable flow taint under both worktree (`action_flow_taint:*`) and task (`action_task_flow_taint:*`) keys and derives canonical main-repo identity across worktrees (`derive_kernel_repo_identity`), while `reconcile_action_effect_authoritative` mirrors reconciled receipts onto `dactyl-db` `dactyl_action_receipts` append-only hash-chained streams.

In `src/decapod/core/action_admission.rs`, authoritative reconciliation
builds a redacted execution reference from the admission, verified witness
and receipt within the successful transaction. It checks the selected task
and live custody against the recorded operation. The existing best-effort
local Dactyl mirror can carry this reference after commit. Its absence
does not establish that no action occurred. The mirror supplies no new
permission and cannot substitute for the canonical execution evidence.

The local action RPC accepts a signed assignment through
`src/decapod/core/action_admission/assignment.rs`. The kernel derives the
subject from live custody and the canonical target. It verifies that subject
using the existing policy signature verifier and the accepted repository's
pinned keys, then consumes the assignment identifier atomically with the
admission nonce. Rechecking the same subject at confined execution protects
against changed custody, altered instructions, expired signatures and changes
to the accepted trust root. The operation ID includes the subject digest,
which binds the existing admission and witness without changing legacy hashes.
The action receipt carries an optional redacted signature reference. Only
the local admission retains the signed envelope and document reference.

## Historical task completion grants (#2065)

The historical preparation path in `src/decapod/plugins/verify.rs` supplies a
canonical validation record to the grant evaluator. In `validate_task_custody`,
only `todo.done` can use that record to satisfy time-only expiry when the task,
owner, and lease generation still match. The completion transaction rechecks
the task contract, dependencies, canonical proof, and integration witness.

## GitHub proof shard identity under selective execution (#2063)

The GitHub source importer in
`src/decapod/core/validation_runtime/snapshot/source_import.rs` derives each core
and CLI shard denominator from the distinct shard keys in the full reviewed
source catalog. The catalog supplies applicable obligations and proven exclusions.
The importer authenticates the uniquely named job and its custody upload for
each applicable job.

## Zero-Em-Dash & `no-ai-slop` mdBook Editorial Cleanup (`docs/book/`, `tests/doc_alignment.rs`, `docs_01m8jh7yhrezrq7q`)

- **Book title, theme cache token & prose rewrite (`docs/book/book.toml`, `docs/book/theme/index.hbs`, `docs/book/src/custom.css`, `docs/book/src/**/*.md`)**: Removes every em-dash (`—`) across raw Markdown/TOML/CSS and rendered mdBook HTML + `llms.txt`, rewrites `index.md` hero H1 (`METACOGNITION FOR CODING AGENTS.`) and prose banned words (`harness`/`harnesses`/`elevate`) without altering literal `decapod integration harness` CLI invocations or `decapod://harness/matrix` resource contracts, bumps `?v=20261128-noslop`, and keeps `src/` and `assets/tools/docs_seo.py` untouched.
- **Landing regression alignment (`tests/doc_alignment.rs`)**: Updates `test_docs_landing_page_links_local_and_cloud_offerings` from `HARNESS AI` to `METACOGNITION FOR` with negative assertions against `HARNESS AI` and `—`.

## mdBook Cross-Site Navigation Alignment (`Proof` & `Research`) (`docs/book/theme/index.hbs`, `docs_01m8jh7yhrezrq7q`)

- **Theme shell navigation (`docs/book/theme/index.hbs`)**: Synchronizes `.decapod-top-links`, `.decapod-footer-links`, and `.decapod-rail-links` with the `decapodlabs.ai` `Proof` (`/proof.html`) and `Research` (`/research/`) routes, retiring all `https://decapodlabs.ai/writing/` links while leaving `docs/book/src/`, `src/`, `tests/`, and `assets/tools/docs_seo.py` untouched.

## Metacognition Documentation Positioning & `docs_seo.py`-Aligned Metadata Architecture (`docs/book/`, `docs_01m8jb0etwq5bh1r`)

- **Metadata propagation without touching `assets/tools/docs_seo.py` (`docs/book/book.toml`, `docs/book/theme/index.hbs`)**: Keeps `assets/tools/docs_seo.py` (embedded in `source_ci_workflow_owned.rs`) and `src/*.rs` completely untouched while leveraging `docs_seo.py`'s `OWNED_META` preservation and first-`<p>` (`>= 40` chars, `<= 160` chars) extraction pipeline so `book.toml` titles/descriptions, `index.hbs` `og:locale`/`og:image:{width,height}`/`llms.txt` alternate link, and chapter lead paragraphs flow automatically into rendered HTML, `CollectionPage`/`TechArticle` JSON-LD, `sitemap.xml`, and `/decapod/llms.txt`.
- **Landing callout & chapter lead restructuring (`docs/book/src/{custom.css,index.md,introduction.md,mental-model.md,quickstart.md,workflows/multi-agent.md}`, `docs/book/src/concepts/{convergence,agent-first,intent,constitution,proof,faq}.md`)**: Adds responsive `.decapod-metacog-callout` styling (`?v=20261128-metacog`) and the `"Why Metacognition?"` callout on `index.md`, adds `"What does metacognition mean in Decapod?"` to `concepts/faq.md`, and aligns lead `<p>` paragraphs across 11 key chapters to 110–158 chars with zero stale MCP or hidden `/pricing` / `$50` copy.

## Interoperability Documentation Alignment & Embedded Agent Doc Packaging (`#2007`)

- **Embedded agent docs compilation (`docs/agent/mcp.md`, `assets/build/compress_constitution.rs`, `src/decapod/core/assets.rs`)**: Updating `docs/agent/mcp.md` automatically refreshes the compressed binary-embedded documentation served by `decapod docs ingest` and `decapod docs show docs/agent/mcp.md`, verified directly against `assets::get_embedded_doc("docs/agent/mcp.md")` in `tests/doc_alignment.rs`.
- **Book & CLI reference alignment (`docs/book/src/concepts/{mcp,interoperability,agent-first}.md`, `docs/book/src/reference/cli.md`, `docs/agent/llms.txt`)**: Grounded directly in `src/decapod/cli.rs` (`McpCommand`, `A2aCommand`, `HarnessCommand`), `src/decapod/core/agent_interop/mcp.rs` (`SUPPORTED_MCP_PROTOCOL_VERSIONS`, `mcp_tools`, `mcp_resources`, `McpServer::handle_tools_call`, `McpServer::handle_resources_read`), `src/decapod/core/agent_interop/a2a.rs`, and `src/decapod/core/agent_interop/registry.rs`, preserving separation between local protocol conformance, live vendor-host activation, cooperative host hooks, and kernel/OS/forge enforcement without altering any runtime Rust code under `src/`.
- **Schema-backed doc-drift regression (`tests/doc_alignment.rs`)**: Imports `decapod::core::agent_interop::mcp::export_mcp_schema()` and `decapod::core::assets::get_embedded_doc` to assert live synchronization between source-defined protocol revisions, tools, resources, embedded agent docs, and public book guidance (including version-qualified `grok 1.0.77` setup and fail-open hook disclosures).

## PR readiness A–H acceptance controls, anti-forgery path enforcement, and GitHub carrier simulation (`#1069`, `#1070`, `#1890`)
- **Opt-in A–H observer harness (`tests/acceptance/native_readiness.py`, `docs/native-readiness-acceptance.md`)**: Preserves default `publication_ready = true` checks in `passed(...)` while supporting `--local-git-target` (`scope == "repository_local_git_readiness"`, `readiness.ready = true`, `publication_ready = false`), clean early non-zero stderr rejection capture in `invoke(...)`, and optional A–H negative control verifiers (`--forged-project`, `--unavailable-external-project` confirming absent `observations.json` / zero local fallback, and `--target-moved-root` invoking `todo done --validated`).
- **Forge-resistant `observed_path` integration check (`tests/consumer_readiness.rs`)**: Exercises `required_observed_path_rejects_forged_trajectory_and_unobserved_remote_carrier` with accepted `observed_path.required = true`, committed forged `sections.trajectory.checks` / `sections.observed_path`, and `host.unobserved_execution = true`, asserting `report.ready == false` (`OBSERVED_PATH_NOT_PROVEN`) and no published `completion/native-readiness-receipt.json`.
- **Automatic `GithubCarrier` fixture harness (`src/decapod/core/validation_runtime/snapshot/{source_import.rs,automatic_tests.rs}`)**: Exposes `source_import::job_name` as `pub(super)` and extends `FixtureRunner::github_get` + `Fixture::new` with `GithubFault` variants (`MissingShard`, `SkippedJob`, `CancelledJob`, `SkippedUploadStep`, `MismatchedHeadRun`) and mock `/actions/workflows`, `/runs`, `/attempts/1/jobs`, and `/artifacts` endpoints exercised by `automatic_github_actions_rejects_missing_shard_skipped_cancelled_and_skipped_upload` and `automatic_github_actions_rejects_mismatched_head_run_and_never_uses_buildkite`.

## Native N-API `AbortSignal::on_abort`, `evalPrompt` parity & Wave 8 pilot observations (`#1277`, `#880`)

- **Cooperative N-API cancellation seam (`bindings/typescript/native/src/lib.rs::execute_rpc_async`)**: Registers `sig.on_abort(...)` on `napi::bindgen_prelude::AbortSignal` to flip the per-invocation `Arc<AtomicBool>` (`CANCELLED`) passed to `AsyncTask::with_optional_signal`, enabling cooperative in-flight abort without global mutable state or process termination.
- **`cli_process` `evalPrompt` stdout-before-exit parsing (`bindings/typescript/src/index.ts::DecapodClient::evalPrompt`)**: Reads `out.stdout` structured JSON first when `decapod eval --stdin --format json` exits non-zero on `status: "block"`, preserving parity with `native_napi::evalPrompt`.
- **Wave 8 compact outcome comparison (`docs/research/host-outcome-pilot/{wave8-input.json,wave8-comparison.json,wave8-host-activation-2026-11-27.md}`)**: Uses `decapod trace flight-recorder compare` over unredacted SHA-256-referenced `codex 0.172.0` and `antigravity 1.5.18` traces (`unverified_pair_identities: []`, `reported_verified_useful_work: 2` governed).

## Hide `/pricing` Navigation & Commercial Copy in mdBook Documentation (`docs/book/`, `docs_01m8h2gp0mg0nnbj`)

- **mdBook theme shell (`docs/book/theme/index.hbs`)**: Drops the three `https://decapodlabs.ai/pricing` anchor links across `.decapod-top-links`, `.decapod-footer-links`, and `.decapod-rail-links` without altering `.decapod-top-links` layout, self-hosted Geist font rules, or `docs/book/src/custom.css`.
- **Book source chapters (`docs/book/src/{index.md,quickstart.md,introduction.md,concepts/faq.md,reference/cloud-projects.md,reference/propodus.md,workflows/multi-agent.md}`)**: Routes the `Decapod Cloud` card primary action on `index.md` to internal `reference/cloud-projects.html` (`Cloud project docs →`), replaces commercial `$50/contributor/repo/mo` / `$0 surprise overages` prose with factual `backend = "cloud"` coordination boundaries, and preserves `https://decapodlabs.ai/signup` and `https://decapodlabs.ai/admin` links with zero edits under `src/`.
- **Alignment test (`tests/doc_alignment.rs`)**: Updates `test_docs_landing_page_links_local_and_cloud_offerings` to assert `reference/cloud-projects.html`, `https://decapodlabs.ai/signup`, `https://decapodlabs.ai/admin`, and absence of `https://decapodlabs.ai/pricing` and `$50/contributor/repo/mo` across `docs/book/theme/index.hbs` and all affected `docs/book/src/` chapters.

## Cross-Harness Continuation Inspection & Stale-Proof Invalidation (`#1367`)

- **Read-only observer exemption (`src/decapod/lib.rs::command_requires_worktree`)**: Exempts `PlanCommand::Status`, `WorkunitCommand::{Get, Status, JournalStatus}`, `TrajectoryCommand::{Status, VerifyResume}`, and `DataCommand::Broker(BrokerCommand::{Audit, Verify, Repair { apply: false, .. }})` from authoring-lease custody rejection so cold replacement actors can inspect canonical state and crash divergences before `todo.handoff`.
- **Stale-pass stripping in `checkpoint_workunit` (`src/decapod/core/workunit.rs`)**: Splits `has_passing_or_hashed_proof` handling so `previous.binding.is_none()` and `WorkUnitStatus::Verified` retain `verify_resume_record` enforcement, whereas non-`Verified` drifted checkpoints clear `proof_results`, `validation_epoch`, `validation_record`, and `proof_hashes` before binding the current commit/custody generation.

## End-to-End Cloud `037` Delegated-Grant Authority Wiring & Local SQLite Isolation (`#1568`)

- **Control-plane authority resolver (`src/decapod/core/db_maintenance.rs`)**:
  - `resolve_cloud_maintenance_authority` validates `delegated_grant_id` (`valid_delegated_grant_id`), acquires a DPoP control-plane handle via `cloud_client::connect_control(&policy.main_root, &identity)`, fetches `propodus_repository_access_v1`, and—when requested—fetches `propodus_delegated_grants_v1`.
  - `evaluate_cloud_capability_with_delegated_grant` additionally checks `grant.grant_policy_digest` against canonical `policy.policy_sha256` (`POLICY_SNAPSHOT_STALE`), while `evaluate_capability_decision_with_cloud_authority` routes unauthenticated callers to `CLOUD_PRINCIPAL_UNVERIFIED`, ungranted `db.recover` owner repair to `evaluate_cloud_capability_decision_with_access`, and all other Cloud capabilities through `evaluate_cloud_capability_with_delegated_grant`.
  - `execute_governed_capability_with_grant` and `build_capabilities_report_with_cloud_authority` replace hardcoded `None` Cloud access inside `lib.rs::{run_database_command, run_governed_database_rpc}` and record `delegated_grant_id` preconditions in the maintenance audit journal.
- **No-SQLite-fallback backend enforcement (`src/decapod/core/db_maintenance.rs`)**:
  - `ensure_local_sqlite_maintenance_backend` guards `run_maintain_{inspect,verify,lock_diagnose,lock_release_own,wal_checkpoint,backup}`, `run_verify_with_bounded_lock`, `run_backup_with_bounded_lock`, and `run_maintain_lock_retry_with_grant`, returning `CLOUD_LOCAL_SQLITE_UNSUPPORTED` on `[repo].backend = "cloud"` without opening or creating `.decapod/data/decapod.db`.

## Container Custody Root-UID Preflight, Supabase 3-Mode Topology & Local PG17 Proof (`#1379`, `#1378`, `#1369`)

- **Privileged container read-only & filesystem preflight (`#1379`, `src/decapod/core/db.rs::storage_health_preflight`, `tests/sqlite_hardening.rs`)**: Under `#[cfg(unix)]`, `storage_health_preflight` inspects `fs::symlink_metadata(store_root)` and rejects `mode & 0o222 == 0` with `STORAGE_PREFLIGHT_FAILED` before `write_probe` so Linux `uid=0` (`CAP_DAC_OVERRIDE`) containers cannot silently bypass `0o555` store permissions; `detect_fs_type` inspects `/proc/self/mountinfo` to fail closed on `UNSUPPORTED_FS_TYPES` (`nfs`, `nfs4`, `cifs`, `smbfs`, `9p`, `vboxsf`) while permitting `virtiofs`/`fuse*`, and `tests/sqlite_hardening.rs` synchronizes `DECAPOD_STORAGE_FAULT_STAGE` via `RwLock<()>`.
- **Supabase 3-mode topology & hosted vs. local disposable PG17 contract (`#1378`, `#1369`, `docs/book/src/reference/supabase-validation.md`, `docs/datastore-v2/cloud-parity-and-boundaries.md`)**: Documents `direct :5432`, `Supavisor session pooler :5432`, and `Supavisor transaction pooler :6543` (`PGRST_DB_PREPARED_STATEMENTS=false`, transaction-local `set_config(..., true)` RLS GUCs) alongside the fail-closed `MANAGED_CLI_FIXTURE_UNAVAILABLE` hosted boundary (`$0/mo`, zero `BYPASSRLS`), and aligns `tests/supabase_service.rs::local_native_managed_project_revocation` with `#1896` seat-revocation diagnostics.

## `#1630` Unified storage field table, compact SQLite write-boundary triggers & v0.169.1 benchmark pipeline (`src/decapod/core/storage_contracts.rs`, `src/decapod/core/houseboat.rs`)

- **Per-column contract registry (`storage_contracts::FIELD_CONTRACTS`, `field_contract_table()`, `postgres_check_constraint_sql`)**: Const-table architecture indexing active persisted columns by `(table, column, field_class, max_utf8_bytes, non_empty, nullable, max_json_depth, max_collection_len, propodus_abi_v1_max_bytes)` and surfacing `field_table` + `propodus_abi_v1_reconciliation` inside `contract_manifest()`.
- **Compact per-table SQLite triggers (`ensure_sqlite_write_boundary_triggers`, `storage_owner.rs::permitted_create_trigger`)**: `todo::ensure_schema` and `events::ensure_tables` attach two triggers per guarded table (`tasks`, `task_verification`, `events`) via single-statement `conn.execute(...)` using `SELECT name FROM pragma_table_info(?1)` and `sqlite_schema` skip checks plus `permitted_create_trigger` so `DECAPOD_STORAGE_OWNER=1` proxy connections succeed cleanly while direct SQL overflows fail closed with `STORAGE_CONTRACT_VIOLATION`.
- **Apples-to-apples v1-vs-v2 synthetic & dogfood benchmark (`houseboat::run_local_storage_compaction_benchmark`, `measure_v1_uncompacted_baseline`)**: Clones the compacted v2 benchmark DB, reconstructs verbose v1 envelopes, clears `storage_component_refs` / `storage_components`, and `VACUUM`s (`1,114,112 -> 946,176` B, `15.07%` savings on 25 tasks / 75 ops, `components_stored = 1`, `component_refs_stored = 75`, `p99 = 318,187 µs`, `max_rss = 21,807,104` B via `libc::getrusage`), complementing `v0.169.1` read-only `DactylBridge::backup` dogfood compaction (`85,794,816` B / `15.98%` saved across `dactyl`, `propodus`, and `decapod`).

## Documentation Reading Shell and First Governed Result Journey (`#1977`, `#1978`, `#1995`)

- **OpenShell-inspired mdBook reading shell & self-hosted Geist typography (`docs/book/theme/index.hbs`, `docs/book/src/custom.css`, `docs/book/theme/fonts/`)**:
  - Replaces Google Fonts CDN imports with self-hosted `Geist-Variable.woff2` and `GeistMono-Variable.woff2` (`OFL-LICENSE.txt`), declares `@font-face` rules targeting mdBook's copied `../fonts/` bundle, appends a cache-busting query token (`?v=20261128-docs-ia`) to `additional_css` links in `index.hbs`, enforces `>= 16px` body copy and `>= 14px` UI/nav/sidebar/table labels, and anchors a single-row sticky cross-site topbar (`#menu-bar`, resetting `#page-wrapper > .page { margin-block-start: 0 }` so `.decapod-article-toolbar` never clips under sticky chrome, with `<button type="button" class="menu-title decapod-docs-chip">` satisfying mdBook v0.4.40 `book.js:635` scroll-to-top with zero page-load exceptions).
  - Removes the redundant `.decapod-sidebar-mobile-links` block completely from the left sidebar, refactors `#decapod-page-toc`, `#decapod-inline-toc-nav`, and `.decapod-rail-links` into semantic vertical `<ul class="decapod-rail-list"><li><a>` lists with `aria-current="location"` synchronized on both scroll and fragment `hashchange` events, fixes light/dark `pre > code` highlight.js contrast across all five mdBook themes (`light`, `rust`, `navy`, `coal`, `ayu`) via unified `--decapod-code-bg: #1b1620` / `#f7efe8` token styles (`>= 4.5:1`), sets explicit `#ffeed9` `background-color` + `#241b24` `a.header` rules on `.decapod-docs-hero`, adds `scroll-margin-top`/`scroll-margin-bottom` clearance across `:is(a, button, input, label, summary, [tabindex], [id], mark)` for fragments, search jumps, and keyboard `:focus-visible`, and wires shared `copyPlainText` with `aria-live="polite"` success/failure feedback across both `#decapod-copy-agent-btn` (`window.__decapodBuildAgentMarkdown`) and per-codeblock `.clip-button` controls plus `⌘K`/`Ctrl+K` search focus.
- **Focused 3-route landing, outcome-only handoff, and First Governed Result journey (`docs/book/src/index.md`, `docs/book/src/quickstart.md`, `docs/book/src/configuration.md`)**:
  - Streamlines `index.md` around three entry routes (`Start locally with your agent`, `Coordinate a team with Cloud`, `Inspect recorded proof`) while preserving all `tests/doc_alignment.rs::test_docs_landing_page_links_local_and_cloud_offerings` invariants (`decapodlabs.ai/pricing`, `signup`, `admin`, `Decapod Local`, `Decapod Cloud`, `$50/contributor/repo/mo`, `$0 surprise overages`).
  - Separates human one-time install/`decapod init` from agent-invoked kernel commands in `quickstart.md`, uses a short outcome-only coding-agent prompt (`Fix the failing retry-backoff test.`) instead of command-checklist incantations, links [Standing Project Delegation](configuration.md#standing-project-delegation) (distinguishing `[governance].main_merge = false` human PR review from explicit `main_merge = true` autonomous merge opt-in), moves legacy JSONL migration and `config-backups` prose to `configuration.md#legacy-upgrades-and-config-backups`, and separates currently demonstrated behavior (`/proof.html`, `tests/workunit_verified_proof_1660.rs`, `#880`) from target outcome-only defaults tracked in `#1981`, `#1982`, and `#1983`.

## Hosted Cloud lease fencing, crash-safe custody reconciliation, and proof-state client (#1809)

- **Custody transport extensions (`src/decapod/core/cloud_proof.rs`)**:
  - Adds `DactylProofControlTransport::from_storage_context(&StorageContext)` and typed client RPCs `custody_renew`, `custody_handoff`, `custody_release`, and `check_shared_resources` targeting `propodus_proof_acceptance_v1` (writes) and `propodus_proof_acceptance_get_v1` (reads).
  - Expands `reconcile_operation_after_unknown` terminal/committed receipt recognition across `custody_bound`, `custody_current`, `custody_renewed`, `custody_handed_off`, `custody_released`, `custody_yielded`, and `custody_revoked`, keeping `heartbeat = true` pinned to `(expected_task_revision, expected_fencing_generation)` (`LEASE_HEARTBEAT_STALE` on mismatch).
- **Durable machine-local lease metadata & crash recovery (`src/decapod/core/cloud_workspace.rs`, `src/decapod/core/authoring.rs`)**:
  - Keeps `CloudCustodyRecord` schema untouched and stores per-`(project_id, task_id)` recovery metadata in private `CloudLeaseMetadata` (`lease_<sha256>.json` inside `CloudCustodyStore`) tracking `pending_operation_id`, `pending_action`, `pending_target_actor`, `scope`, `intent_anchor`, and `last_attestation_*` outside `.decapod/data/decapod.db`.
  - `custody_renew_or_reconcile`, `custody_handoff_or_reconcile`, and `custody_release_or_reconcile` share `should_preserve_pending_operation` (`CLOUD_OUTCOME_UNKNOWN`, `CLOUD_CONTROL_UNAVAILABLE`, `CLOUD_QUOTA_EXCEEDED`), reconcile persisted `pending_operation_id` via `get_operation` before re-submitting writes across CLI restarts, and delegate `authoring::enforce_shared_resource_available` on Cloud brokers to `enforce_cloud_shared_resources`.
- **Non-fabricated proof capture & parity alignment (`src/decapod/core/todo.rs`, `src/decapod/core/cloud_parity_matrix.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  - `todo::build_cloud_proof_capture_request_with_store` binds real workspace `CloudCustodyStore` or container-relay (`RelayProofControlTransport`) `(workspace_id, custody_id, task_revision, fencing_generation)` into `ProofSubject` (`CLOUD_CUSTODY_UNBOUND` when absent), pre-checks `custody_get` on `todo done --validated`, routes `todo claim`/`renew`/`heartbeat`/`release`/`yield`/`handoff` through `DactylTodoStore` + `CloudCustodyStore`, exposes `CloudCommand::Proof`, and promotes `todo.lease.lifecycle` to `SupportedLogicalParity` (`cloud_parity_matrix.rs`).

## Opt-in A2A HTTP transport & replay-safe adapter (`#873`)

- **Transport boundary (`src/decapod/core/http_transport.rs::HttpTransportConfig::allow_a2a_routes`)**: Opt-in flag (default `false`) admitting `GET /.well-known/agent.json`, `GET /a2a/v1/card`, and `POST /a2a/v1/{handoff,tasks/inspect,tasks/cancel}` through the existing `serve_on_listener` pipeline (constant-time Bearer auth, loopback Host/Origin checks, `Idempotency-Key` / `X-Decapod-Request-Id` replay/conflict cache, and `max_requests` exit cap).
- **A2A HTTP state & pure-tokio client (`src/decapod/core/agent_interop/a2a.rs`)**:
  - `A2aHttpServerState` holds up to `MAX_A2A_HTTP_TASK_RECORDS` (`256`) non-authoritative `A2aTaskRecord` entries; `handle_handoff` evaluates incoming envelopes strictly against server-owned `LocalHandoffContext` (`resolve_local_handoff_context`) rather than caller-supplied context overrides and rejects replays against canceled tasks.
  - `A2aHttpClient` executes bounded HTTP/1.1 requests over `tokio::net::TcpStream` (`tokio::time::timeout`) for `fetch_agent_card`, `submit_handoff`, `inspect_task`, and `cancel_task` without introducing blocking `std::net::TcpStream` or new Cargo dependencies.

## Harness discovery lifecycle & rollback architecture (`#875`)

- **Snapshot storage boundary (`src/decapod/core/agent_interop/registry.rs::capture_rollback_snapshot`, `rollback_harness_package`)**: Stores pre-install/pre-update file snapshots (`HarnessRollbackSnapshot`) strictly in gitignored `.decapod/data/harness-backups/<slug>.json` with atomic writes and symlink refusal (`ensure_non_symlink_path`), keeping authored configs untouched on rollback or removal.
- **Binary & skew verification (`inspect_harness_package`, `update_harness_package`)**: Validates explicit executable paths (`executable_exists_on_disk_or_path`), compares embedded `decapod_version` against `CARGO_PKG_VERSION`, and inspects `decapodDisabled` / `enabled: false` flags without invoking external LLM endpoints.

## Cloud MCP/Integration Dactyl boundary & schema-inspection hygiene (`#1120`, `#1221`, `#1110`, `#1735`)

- **Shared fail-closed Cloud RPC check (`src/decapod/core/cloud_parity_matrix.rs::is_cloud_unsupported_rpc_op`)**: Derives MCP mutation denial directly from `build_parity_matrix().unsupported_cloud_operations`, wired through `McpServerConfig::cloud_backend` (`src/decapod/lib.rs::run_mcp_command` -> `src/decapod/core/agent_interop/mcp.rs`).
- **Parameterized schema inspection (`src/decapod/core/legacy_todo_recovery.rs::table_columns`)**: Queries `SELECT name FROM pragma_table_info(?1)` with an explicit table allowlist, removing raw `PRAGMA` formatting while preserving byte-snapshot isolation.
- **ADR assurance tracking (`docs/architecture/agent-interop-adr.md`)**: Records offline Cloud/Dactyl parity and fail-closed MCP/CLI gates while keeping external hosted Supabase service verification and live third-party host runs explicitly partial.

## Cloud workspace creation, container relay, and `govern policy` routing (#1886)

- **Early-dispatch file-only Cloud policy route (`src/decapod/lib.rs::is_cloud_file_only_command`)**: Includes `GovernCommand::Policy(_)` so `decapod govern policy` operates on repository-local Git/config state and Propodus `propodus_governance_v1` Cloud approvals rather than rejecting with `PUBLIC_CLOUD_BACKEND_UNAVAILABLE`.
- **Cloud workspace admission & container-relay handling (`src/decapod/core/workspace.rs::ensure_cloud_workspace`, `src/decapod/core/cloud_workspace.rs::admit_cloud_checkout`)**:
  - `admit_cloud_checkout` parses branch-embedded task IDs via `extract_task_ids_from_branch` and fails closed with `TODO_CUSTODY_REQUIRED` whenever `branch_task_ids` is non-empty and none match an active hosted claim.
  - `ensure_cloud_workspace` validates `WORKSPACE_DESTINATION_MISMATCH` before branching/reusing an active isolated worktree, skips host-credential discovery and container launching when `cloud_workspace::is_container_relay_active()` is true by delegating directly to `cloud_workspace::check_cloud_authoring(..., true)`, and gates `ensure_container_workspace` on `config.use_container && !status.container.in_container` in both `ensure_workspace` and `ensure_cloud_workspace`.
- **Cloud non-CI, policy, and container-relay integration harness (`tests/cloud_workspace_validation_1886.rs`)**: Extends `CloudControlServer` to mock `/rest/v1/rpc/propodus_governance_v1` (`authorize_exception`, `verify_decision`) and adds `accepted_cloud_workspace_ensure_non_ci_validate_policy_approve_and_container_relay`.

## Section 10 storage bounds, $O(N)$ lossless compaction & fail-closed Cloud boundaries (`#1630`, `#1933`–`#1936`, `#1110`, `#1118`, `#1120`, `#1132`, `#1220`, `#1221`, `#1369`, `#1378`)

- **Non-task write admission & logical contract sync (`src/decapod/core/storage_contracts.rs`, `src/decapod/plugins/*.rs`, `docs/datastore-v2/logical_contract_v1.json`)**:
  - `validate_knowledge_write`, `validate_knowledge_promotion`, `validate_federation_node_write`, `validate_federation_edge_write`, `validate_health_claim_write`, `validate_health_proof_write`, `validate_decide_session_write`, `validate_decide_record_write`, `validate_cron_write`, `validate_reflex_write`, `validate_feedback_write`, `validate_archive_write`, `validate_aptitude_pattern_write`, `validate_aptitude_observation_write`, and `validate_lcm_ingest_write` enforce UTF-8 byte bounds, NUL-byte rejection, JSON depth (`MAX_JSON_DEPTH = 32`), and `MAX_EVIDENCE_REFS_PER_RECORD = 128` at write admission without truncating historical reads.
  - `docs/datastore-v2/logical_contract_v1.json` is updated to all `36` consolidated tables (adding `repository_scope`), aligned `limits`, and `sql_boundary_parity` (`str::len`, SQLite `length(CAST(col AS BLOB))`, Postgres `octet_length(convert_to(col, 'UTF8'))`).
- **Rowid-paginated compaction & dogfood snapshot benchmark (`src/decapod/core/storage_compaction.rs`, `src/decapod/core/houseboat.rs`)**:
  - `compact_historical_events`, `collect_event_embedded_component_keys`, and `logical_events_inventory` page `events` by `rowid > ?1 ORDER BY rowid ASC LIMIT 1024`, keeping every batch inside `dactyl-db`'s per-query row quota and eliminating $O(N^2)$ full-table scans while `logical_events_inventory` accumulates 32-byte per-row SHA-256 digests sorted deterministically by `(seq, event_id)`.
  - `houseboat::run_snapshot_compaction_benchmark` (`decapod houseboat storage-snapshot-benchmark --source-data <dir> --scope <label>`) clones read-only via `DactylBridge::open_canonical(..., AccessMode::ReadOnly)` + `backup` into an isolated temp directory, runs `compact_datastore_lossless(..., false, false)` + `reclaim_pages_explicit`, and captures pre/post byte counts and reconstruction latencies (`logical_inventory_ms`, `task_journal_verify_ms`, `todo_events_query_ms`).
- **Cloud SQLite isolation & non-todo boundary gating (`src/decapod/lib.rs`, `src/decapod/core/cloud_parity_matrix.rs`)**:
  - `lib.rs::ensure_session_valid` skips `todo::cleanup_stale_agent_assignments(&store_root, ...)` whenever `is_cloud` is true so expired `.decapod/sessions/*.session.json` auto-renewal never touches `.decapod/data/decapod.db`.
  - `is_cloud_file_only_command` inspects `predecoded_rpc_request` for `decapod rpc --stdin`, `handle_store_upsert` / `handle_store_query` fail closed via `cloud_workspace::is_cloud_project`, and `cloud_parity_matrix::build_parity_matrix` explicitly marks 17 non-todo stores/operations (`knowledge.store`..`store.query`) as unsupported with `never_falls_back_to_sqlite = true`.
- **Durability/replay extensions & reconciliation docs (`tests/crash_durability_1934.rs`, `tests/lease_fencing_consistency_1935.rs`, `tests/derived_replay_1936.rs`, `tests/cloud_cli_boundary.rs`, `tests/single_datastore.rs`, `docs/datastore-v2/proof-ledger.json`)**:
  - Adds Cloud `OutcomeUnknown` crash isolation, clock-skew lease/custody checks, deterministic Cloud parity replay checks, single-DB `36`-table reconciliation (`#1118`/`#1132`), `MANAGED_CLI_FIXTURE_UNAVAILABLE` hosted proof status (`#1369`/`#1378`), and explicit `#1220` pure-Rust vs `dactyl-db` SQLite conflict record.

## Deterministic RPC/MCP/HTTP failure recovery derivation (`#1948`)

- **Shared recovery classifier (`src/decapod/core/rpc.rs::derive_failure_recovery`)**: Centralizes `FailureClass` (`AuthorityRequired`, `UnknownOutcome`, `StaleState`, `WorkspaceCustody`, `SessionCustody`, `FailedProof`, `RetryablePreflight`, `InvalidInput`, `Unsupported`) so `error_response`, `mcp_denied_result` (`src/decapod/core/agent_interop/mcp.rs`), and `http_transport::error_code_json` (`src/decapod/core/http_transport.rs`) derive consistent, redacted, bounded `ContextCapsule`, `Blocker`, `AllowedOp`, and `RpcError.details` payloads without a second error interpreter.
- **Structured pre-dispatch RPC failure emission (`src/decapod/lib.rs::emit_rpc_error_response`, `classify_decapod_error_for_rpc`)**: Converts `DecapodError` failures from `enforce_worktree_requirement_for_rpc`, `ensure_session_valid`, `enforce_constitutional_awareness_for_rpc`, `cloud_admin_rpc_response`, and RPC handlers into structured `RpcResponse` JSON + trace entries before returning `Err(err)`, while `handle_context_resolve` clears `context_capsule` if `context_budget_exceeded` remains over `MAX_CONTEXT_ENVELOPE_BYTES`.
- **Projection fidelity (`src/decapod/core/projection.rs`)**: Extends `classify_response` with refusal codes (`worktree_isolation_required`, `protected_branch`, `constitutional_awareness_required`, `policy_denied`, `human_authorization_required`, `controller_contract_unsupported`, etc.) and preserves `context_capsule` and `error.details` on `ToolOperationProjection` (`#[serde(skip_serializing_if = "Option::is_none")]`).

## Commercial reservation diagnostics, automatic repository reconciliation, and `OperationalDisposition` integration (issues #1896, #1859, #1895)

- **Unselected-project routing & reconciliation (`src/decapod/core/cloud_project.rs`)**: Splits `cloud_project::route` so unset `record.selection` invokes `AccountOperation::Status` (`route_from_status`), handles `registration_required`, persists the resolved `<org_uuid>/<repo_uuid>` selection on authorized projects, and delegates unresolved slug lookups to `reconcile_originating_repository` (disambiguating multiple matching projects via `decapod cloud project use`, or returning typed `PaymentRequired` / `AdminApprovalRequired` / `RepositoryDenied` diagnostics).
- **Typed `dactyl-db 0.21.0` disposition & commercial diagnostics (`Cargo.toml`, `Cargo.lock`, `src/decapod/core/error.rs`, `src/decapod/core/cloud_client.rs`)**: Upgrades `dactyl-db` to crates.io `=0.21.0`, introduces `transport_error_for_operation` consuming `DactylError::operational_disposition(OperationKind)` (`Reconcile -> OutcomeUnknown`, `InspectAndDecide` conflict -> `ActionRequired`, `Retry -> Offline/ProviderUnavailable` with `retry_after_seconds`, `Stop` -> typed auth/quota/denial), preserves admin-mutation uncertainty in `admin_transport_error`, extends `CloudAuthErrorCode` with the 7 Propodus commercial disposition variants + `order_pending`, and redacts `t_<32hex>` / DSNs in `enrich_diagnostic` (`is_safe_public_org_id`).

# Architecture

## Batch proof boundary (#2637–#2638)

The disposable assembler in `tests/batch_admission/replay.py` builds an ordered
multi-parent commit from verified material and one rendering of pinned files.
Its local provider in `target.py` fences concurrent writers through Git ref
transactions. Independently, `core::source_merge_verdict::shadow_batch_evidence`
compares the tested and current batch and delegates check evaluation to
`evaluate_source_merge_verdict`. Neither component can drive the forge publisher.

## Bounded-parallel custody download, unbundled CLI/core targets & next-hop workflow admission (`#1400`, `#1573`, `#1672` Hop 1)

- **Batch `Runner` & `OfficialCli` execution (`src/decapod/core/snapshot_provider/mod.rs`)**: Extracts `OfficialCli::prepare_command` and `OfficialCli::run_prepared_command` (preserving `GITHUB_TOKEN`/`GH_TOKEN`/Buildkite env scrubbing and `ProcessLimits`) and implements `Runner::execute_batch` / `OfficialCli::execute_batch` using `std::thread::scope` (`MAX_CONCURRENT_SUBPROCESSES = 6`, checking `budget.remaining()` and `budget.cancel` per task, returning deterministic ordered outcomes).
- **Ordered batch ZIP verification & source import (`src/decapod/core/snapshot_provider/github_artifacts.rs`, `src/decapod/core/validation_runtime/snapshot/source_import.rs`)**: `GithubWorkflowInventory::download_artifacts_batch` resolves metadata once, invokes `runner.execute_batch` for resolved `GithubArtifactZip` specs, and applies `verify_zip_reply` (`size_in_bytes`, `sha256:` digest, ZIP extraction bounds). `github_sources` pre-validates every required job and upload step, collects distinct missing artifact names, fetches them in one `download_artifacts_batch` call per workflow run, and retains final `discover_workflow` + `artifact_snapshot` equality checks.
- **Unbundled integration graph (`.config/build/decapod.BUILD.bzl`, `assets/tools/source_ci_profile.rs`, `tests/*.rs`)**: Moves shared `CARGO_BIN_EXE_decapod` / `RUNFILES_DIR` binary and fixture helpers to `tests/support/cli_bin.rs`, keeps `justfile_inventory` in `tests/cli_contracts.rs` (preserving `golden-vectors-macos`), runs `effective_grant_cli_contracts`, `entrypoint_validation_contracts`, `consumer_readiness`, `init_ci_scaffolding`, `init_config_behavior`, `infer_precision`, and `sqlite_maintenance` as standalone Bazel targets without `"exclusive"` or `--test-threads=1`, and removes the two redundant `--exact` `//:group_broker` commands from `selective-core-1`.
- **Two-hop transition digest (`src/decapod/core/readiness_profile.rs`, `src/decapod/core/init_reconciliation/mod.rs`)**: Adds `reviewed_next_hop_workflow_digests()` and `is_reviewed_workflow_digest()` used by `required_source_catalog_with_executor` and `init_reconciliation::reconcile`, preserving `RULE-POLICY-003` fault detection in `tests/governance_fault_detection_1795.rs`.

## Terminal reflection recovery & machine-only task archive boundaries (`#1956`, `#1957`)

- **Stopped-branch archival vs new workstream boundary (`docs/agent/error-recovery.md`, `docs/agent/state-model.md`, `src/decapod/core/governance_document.rs`, `src/decapod/core/mentor/reflection.rs`)**:
  - `governance_document::checkpoint` permits committing an archival WIP checkpoint (`git add -A -- ':!.decapod/governance.json'`) on the stopped branch while `reflection::check_execute` continues failing closed (`REFLECTION_BLOCKED: obligations_regressed`) and `begin_pr_from_context` refuses unmerged rotation (`GOVERNANCE_PR_NOT_ACCEPTED`).
  - `workspace::ensure_workspace` seeds a clean `.decapod/governance.json` off the accepted base for the follow-up task without copying or mutating the stopped branch's `sections.plan.reflection`.
- **Machine-only operational task archival (`docs/agent/error-recovery.md`, `src/decapod/core/todo.rs`, `src/decapod/plan_governance.rs`)**:
  - `todo::update_status_with_verification` transitions `status` from `'done'` to `'archived'` (`task.archive` policy-gated by `verified` trust + `govern policy grant`/`approve`) while preserving `completed_at`, `task_verification` (`CLAIMED`/unverified), and append-only `task.done` + `task.archive` events, removing the operational task from `collect_unverified_done_todos` (`WHERE t.status = 'done'`).

## Section 9 GHA artifact collection & Cloud transition architecture (`#1400`, `#1573`, `#1833`)

- **Shared ZIP verifier & inventory download (`src/decapod/core/snapshot_provider/github_artifacts.rs`, `src/decapod/core/validation_runtime/snapshot/source_import.rs`)**: `download_zip_verified` centralizes ZIP fetch, exact `size_in_bytes` assertion, and `ArtifactFiles::verified` SHA-256 verification for both standalone `github::download` and `GithubWorkflowInventory::download_artifact`. `github_sources` downloads via `inventory.download_artifact` and verifies `current.artifact_snapshot(name) == Some((id, digest, size))` alongside `Run`/`Jobs` equality after the workflow loop.
- **`ApprovalInput::cloud_decision` ordering (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/repository_profile.rs`)**: `ApprovalInput` holds `cloud_decision: Option<std::ffi::OsString>` (`DECAPOD_REPO_TRANSITION_DECISION_ID`), and `verify_accepted_transition` evaluates `verify_signed`, then `cloud_backend` + `verify_cloud`, and only then gates local SQLite fallback behind `!approval.ci_local`.

## Section 11 governance, knowledge convergence, constitution admission, and Cloud delegated grants (#657, #1774, #1763, #1568)

- **Provenance-aware knowledge convergence & supersession (`src/decapod/plugins/knowledge.rs`, `src/decapod/plugins/federation_ext.rs`, `src/decapod/lib.rs`)**:
  - `canonical_conflict_scope` normalizes `"root"` and `"repo"` into `"repo_wide"` before conflict grouping, `conflict_group_key` groups `merge_key` records and falls back to `(scope, normalized_claim_or_title)` when `merge_key` is unset, and `context_supersedes_map` reads `node_edges` (`edge_type = 'supersedes'`) for `federation` context entries so superseded targets are filtered from operative packets without dropping history.
  - `resolve_context` aggregates per-entry `helped` / `hurt` feedback, excludes records where `hurt >= 2 && hurt > helped` under `excluded` reason `"negative_retrieval_bias"`, sorts active entries by `(net_helpfulness DESC, helped DESC, rank ASC)` and deterministic `ts`, and `is_valid_provenance` enforces HTTPS (or loopback HTTP) plus control/whitespace rejection on `url:` sources.
  - `add_scoped_knowledge_inner` handles both `add_scoped_knowledge` and `add_attested_superseding_knowledge`, validating explicit `--supersedes` targets via `supersede_knowledge` and recording `supersedes_id` during `handle_store_upsert`.
- **Separated temporal facets, contextual supersession, and evolution lineage (`src/decapod/plugins/knowledge.rs`, `src/decapod/plugins/federation.rs`, `src/decapod/plugins/federation_ext.rs`, `src/decapod/core/compositional_authority.rs`, `src/decapod/core/observability_projections/timeline.rs`, #2051)**:
  - `KnowledgeContextRecord` and `TimelineEntry` preserve separated `TemporalFacets` (`event_time` + `TemporalPrecision`, `observed_at`, `recorded_at`, `source_revision`, `decision_effective_at`, `decision_revoked_at`, `uncertainty_flags`) and `TemporalLineageRef` (`repository`, `stream`, `sequence`, `event_id`, `source_revision`, `task_revision`, `custody_generation`) derived from canonical `events` streams without SQLite schema migrations or reliance on SQL `rowid`. Legacy records with absent temporal metadata preserve `event_time = None` / `TemporalPrecision::Unknown` honestly without synthesizing current timestamps.
  - `knowledge::resolve_context` enforces contextual temporal selection rather than latest-text-wins: authorized revocations (`federation::revoke_node_at`, `knowledge::revoke_knowledge_decision`) remove operative authority at `decision_revoked_at` while remaining queryable at earlier `as_of` instants (`evaluation_mode = "historical_as_of"` vs `"current_operative"`), late retellings of older `event_time`s or mismatched source revisions cannot override newer accepted decisions (`historical_retelling_superseded`), low-trust observations remain subordinate to accepted decisions (`low_trust_dispute_subordinate`), and repeated allegations deduplicate via `claim_identity` without frequency upgrading authority or provenance (`ClaimEvolutionKind`).
  - `IncrementalProjectionState` keys observations by `(repository, stream, seq, event_id)` with per-stream watermarks (`stream_watermarks`), explicit `HistoryCompletenessMarkers` (sequence gaps, partial records, compacted retention floors, independent Git/workspace/stream coordinates), separate historical vs current verdict evaluation (`projected_task_verdict_at`, respecting `custody_generation` for reclaimed work and `supersedes_event_id` for corrections), and a `HISTORICAL_SNAPSHOT_RELABEL_DENIED` guard preventing live snapshots from being relabeled as historical state.
- **Constitution admission non-self-promotion guards (`assets/build/constitution_admission.rs`)**:
  - `validate` checks `!BINDING_NODES.contains(&id.as_str()) && node.get("authority_review").is_some()` on `"advisory"` nodes (`CONSTITUTION_AUTHORITY_REVIEW`), rejects `sections.enforcement` / `sections.claims` alongside top-level `enforcement` / `claims` (`CONSTITUTION_UNSUPPORTED_ENFORCEMENT`), and verifies `core/SPECS.sections.apply` retains `"admission registry"` and `"advisory"` (`CONSTITUTION_BINDING_CONTROL_REMOVED`).
- **Propodus `037` delegated-grant wire parser & parity test (`src/decapod/core/db_maintenance.rs`, `tests/cloud_wave_parity.rs`)**:
  - `parse_cloud_delegated_grant_status` accepts boolean `expired` or falls back to parsing RFC3339 `expires_at` (`exp <= OffsetDateTime::now_utc()`, failing closed when missing/unparseable) and reads `grant_policy_digest` or Propodus `037`'s `policy_digest`; `cloud_delegated_grants_037_rpc_wire_contract` exercises `fetch_cloud_delegated_grant_status` and `evaluate_cloud_capability_with_delegated_grant` end-to-end over DPoP-signed loopback HTTP (`POST /rest/v1/rpc/propodus_delegated_grants_v1`).

## Decapod Cloud mdBook landing, shell navigation, and guide documentation (`docs/book/`, `docs_01m8bj4zfm0sm21e`)

- **Shell navigation & brand assets (`docs/book/theme/index.hbs`, `docs/book/src/custom.css`)**: Routes header/sidebar/footer/rail brand and media links to `https://decapodlabs.ai/` and adds `Pricing` (`https://decapodlabs.ai/pricing`) and `Admin` (`https://decapodlabs.ai/admin`) to `.decapod-top-links`, `.decapod-footer-links`, and `.decapod-rail-links` with tightened `.decapod-top-links` spacing to keep the sticky top bar single-line on desktop.
- **Offerings section & card actions (`docs/book/src/index.md`, `docs/book/src/custom.css`)**: Adds `.decapod-offering-badge.badge-cloud` (warm coral/espresso light and dark theme styles) and `.decapod-offering-actions` flex layout pairing `View Cloud pricing ↗` (`https://decapodlabs.ai/pricing`) and `Organization Admin ↗` (`https://decapodlabs.ai/admin`) on the Decapod Cloud card.
- **Guide & reference alignment (`docs/book/src/{introduction.md,quickstart.md,workflows/multi-agent.md,concepts/faq.md,reference/propodus.md,reference/cloud-projects.md}`)**: Adds consistent Decapod Cloud pricing and Organization Admin links across onboarding, workflow, FAQ, and reference chapters without altering Rust CLI/RPC modules or `.decapod/config.toml` schema.

## Selective core CI shard selection alignment (`assets/tools/source_ci_profile.rs`)

- **`profile::selected` (`Selection::Core`)**: Matches `check.id` so `"selective-core-2"` and `"selective-core-3"` return `core_full(paths)` while `"selective-core-1"` and `"selective-core-status"` remain selected for any `src/decapod/core/` or `core_test_inputs(p)` match, keeping `selected(...)` and `commands(...)` consistent without altering `core_full(paths)` or `selective-cli-*`.

## Section 12 Library-Safe Rust Dispatch, `decapod-napi` Addon, Harness Installer, and `Arm::Static` Outcomes (#875, #1277, #1095, #880)

- **Caller-isolated in-process Rust dispatch (`src/decapod/lib.rs`)**:
  - `dispatch_rpc_request_internal`, `enforce_worktree_requirement_for_rpc_in_dir`, `ensure_session_valid_in_dir`, `auto_acquire_session_with_cache`, `enforce_constitutional_awareness_for_rpc_for_agent`, and `mark_*_for_agent` parameterize `invocation_dir`, `agent_id`, `session_password`, and `allow_process_session_cache` through `RpcCtx<'a>`.
  - `execute_library_rpc(req, cancelled)` mirrors CLI `schema.get` short-circuit behavior, enforces explicit non-empty `agent_id` and `RPC_OPS` membership, keeps `allow_process_session_cache = false` so concurrent in-process callers never share `SESSION_P_VAL`, and checks `AtomicBool` (`CANCELLED`) at entry, pre-dispatch, and post-dispatch boundaries.
- **Native TypeScript binding & automatic Pi lifecycle enforcement (`bindings/typescript/native/**`, `bindings/typescript/src/index.ts`, `packages/pi-decapod/src/index.ts`)**:
  - `bindings/typescript/native/Cargo.toml` defines an isolated `[workspace]` crate `decapod-napi` (`napi = "3.16"`, `napi-derive = "3.7"`) linking `decapod` (`default-features = true`) and exposing `execute_rpc_sync`, `execute_rpc_async` (`AsyncTask` + `AbortSignal`), `eval_prompt`, `validate_darkmatter_snapshot_json`, `harness_compatibility_matrix_json`, `generate_harness_package_json`, `kernel_version`, and `cancel_flag_smoke_test`.
  - `DecapodClient` dispatches via `native_napi` whenever a built `decapod.<platform>-<arch>.node` addon is resolved or configured, otherwise preserving `cli_process` (`fallbackActive = true`); `registerPiDecapodHooks` binds host `input`, `before_agent_start`, `tool_call`, `tool_result`, and `session_shutdown` events to prompt safety eval, `context.resolve`, protected-branch mutation refusal, and settlement gates.
- **Executable harness install/remove & 3-arm outcome comparison (`src/decapod/core/agent_interop/registry.rs`, `src/decapod/core/flight_recorder/outcomes.rs`)**:
  - `HarnessPackageManifest` adds `skill_path_hint`, `skill_markdown`, `plugin_path_hint`, and `plugin_payload`; `install_harness_package` / `remove_harness_package` write/merge JSON configs, `PreToolUse` hooks (`decapodManaged = true`), `SKILL.md`, and OpenCode plugins without clobbering unrelated user entries or following symlinks.
  - `outcomes::Arm::Static` supports 3-arm (`baseline`, `static`, `governed`) paired comparisons while keeping `[Baseline, Governed]` at summary indices `0` and `1` and enforcing `harmful_context_rate` requires `context_delivery == Some(true)`.

## Source-CI executor definition mode admission (`src/decapod/core/validation_runtime/executor_contract.rs`)

- **`is_valid_definition_entry` & `capture`**: Extracts `is_valid_definition_entry(path, entry)` so `profile::definition_files()` entries ending in `.sh` accept `100644 blob ` or `100755 blob ` (single-line `git ls-tree` output), while non-`.sh` definition files, `assets/tools/source_ci_custody.rs` protocol marker checks, and `verify_carrier_modes` retain strict `100644 blob ` enforcement.
- **Stale accepted-base inventory reconciliation (`src/decapod/core/repository_profile.rs`)**: `qualifies_stale_accepted_base_inventory_reconciliation` computes `base_tree` and `head_tree` via `compute_git_tree_source_inventory` and admits the `repo.pr-readiness.v1` transition in `verify_accepted_transition` only when `commands_preserved && candidate.reviewed_commands_digest == accepted.reviewed_commands_digest`, both `base_tree.inventory.digest()` and `head_tree.inventory.digest()` equal `candidate_sources_digest`, and `compute_inventory_diff_paths(&base_tree, &head_tree)` is empty.

## Proof-relevant `repo.pr-readiness.v1` transition scoping, diagnostics, and human-auth guidance (`#1949`)

- **Unreferenced non-workflow helper & uncoupled manifest transition qualification (`src/decapod/core/repository_profile.rs`)**:
  - `qualifies_non_proof_source_inventory_transition` checks exact `base_tree` and `head_tree` SHA-256 inventory digests via `compute_git_tree_source_inventory`, extracts `compute_inventory_diff_paths`, verifies every changed path passes `is_candidate_non_proof_path` (either `is_non_ci_helper_path` or a `routine_manifest_ecosystem` manifest/lockfile—`Rust`, `Node`, `Python`, `Go`, `Container`, `ReleaseMetadata`—not coupled via `ecosystem_is_coupled_to_text` to `accepted_commands` or `accepted_contract`, excluding workflows and `catalog_source_paths()`), and builds a multi-hop BFS closure via `collect_proof_relevant_blobs` (propagating exact path references, `same_dir_helper_referenced_in_text`, and ecosystem coupling across bounded UTF-8 blobs in `accepted_base_sha`).
  - `changed_inventory_paths_between` exposes the sorted diff paths for `verify_accepted_transition` error details (`transition_id=...`, `scope=...`, `changed_paths=[...]`), directing PR review/merge or signed/Cloud decision env approvals without emitting manual `decapod govern policy approve` CLI instructions.
- **Pre-execution diagnostic propagation & untruncated text rendering (`src/decapod/core/validation_rules.rs`, `src/decapod/core/validate.rs`)**:
  - `evaluate_policy_transition_with_approval` returns `(RuleVerdict, Option<PolicyTransitionDiagnostic>)` and `evaluate_rule` populates `RuleEvaluationResult.message`, `remediation.observed_condition`, `remediation.affected_paths`, and concrete `transition_id` substitutions in `remediation.required_steps`.
  - `validate::untruncated_policy_transition_failures` and `validate::render_validation_report` emit every `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` failure untruncated in both default text and `-v` modes alongside the existing `issues` summary.
- **Human-authorization guidance routing (`src/decapod/core/validate.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/lib.rs`)**:
  - `ValidationContext.human_authorization_required` tracks failed/stale rules where `human_authorization_required && !autonomous_remediation_permitted` and propagates `ValidationReport.human_authorization_required` to `lib.rs::run_validate_command`, selecting `ValidationGuidance::for_human_authorization_required()` (`owner: "human"`, `next_action: "request_human_authorization"`), matched in `validation_runtime.rs` when `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` blocks adapter selection or project loading.

## Dactyl `0.19.1` dependency & trust boundary alignment (`Cargo.toml`, `Cargo.lock`, `MODULE.bazel.lock`)

- **Canonical storage client upgrade (`dactyl-db = "=0.19.1"`)**: Aligns Decapod's `sqlite` / `neon` / `supabase-cloud` storage dependency (`Cargo.toml`, `Cargo.lock`, `MODULE.bazel.lock`) to the newly released `dactyl-db 0.19.1` crate from crates.io (incorporating Dactyl's permanent `#1944` trust/zero-egress gate and advisory lockfile updates while preserving `quinn-proto >= 0.11.19`, `quinn-udp >= 0.5.16`, and `rustix >= 1.1.6`).

## Kernel workload benchmarks & bounded diagnostic telemetry (`#1938`, `#1095`, `src/decapod/core/telemetry.rs`, `tests/kernel_workload_1938.rs`)

- **Bounded diagnostic telemetry core (`src/decapod/core/telemetry.rs`, `src/decapod/core/mod.rs`)**:
  - `TelemetryRingBuffer` initializes a per-instance 32-byte CSPRNG `ephemeral_salt` (`ring::rand::SystemRandom`), enforces clamped `TelemetryRetentionPolicy` caps (`HARD_RING_BUFFER_CAPACITY = 512`, `HARD_STAGE_CARDINALITY = 32` collapsing overflow stages into `"overflow:other"`, `HARD_BUCKET_CARDINALITY = 128`, `HARD_RETENTION_SECS = 7d`, `MAX_DIAGNOSTIC_LABEL_BYTES = 64`), FIFO eviction, fail-closed `allow_identifier_observation: bool` (default `false`), and explicit eviction/overflow counters (`TelemetryBoundAccounting`).
  - `compute_latency_quantiles_us` computes exact nearest-rank `p50_us`/`p95_us`/`p99_us`/`max_us` separately for `queue_wait`, `execution`, and `lock_wait`, returning `None` when unobserved rather than fabricating zeros.
  - `record_broker_event`, `record_trace_event`, and `collect_workspace_diagnostic_telemetry` reuse `BrokerEvent`, `TraceEvent`, `.decapod/governance.json` validation receipts, and read-only SQLite `tasks`/`agents`/`events` counts via `db::db_connect_readonly_bounded`, keeping product diagnostics strictly separate from Propodus (`#230`) service SLOs and Dactyl (`#144`) transport budgets (`SCOPE_SEPARATION_NOTE`).
- **Projection wiring (`src/decapod/core/observability_projections/telemetry.rs`)**:
  - `ExecutionTelemetryProjection` embeds `operational_diagnostics: DiagnosticTelemetryReport` computed over accepted `TelemetryEventSample`s (with optional `queue_wait_us`, `execution_us`, `lock_wait_us`, `proof_freshness`), passes `None` for `repo_identifier` into `TelemetryRingBuffer::report` by default, and enriches `project_execution_telemetry` with workspace `WorkloadSizeMetrics`.
- **Whole-kernel workload harness (`tests/kernel_workload_1938.rs`, `tests/core/core.rs`, `.config/build/decapod.BUILD.bzl`, `docs/kernel-workload-baseline.md`)**:
  - Runs deterministic fixed-seed (`0xDECA_90D4_1938_0001`) small/medium/large skewed benchmarks covering concurrent `todo` claim/renew/release + conflict retry, cold/warm subject reads, replay + `task_journal_verify`, `_ce_v1` event compaction + GC + `reclaim_pages_explicit`, `db_maintenance::{run_maintain_inspect, run_maintain_verify, run_maintain_wal_checkpoint}`, and `pre_build_validate::evaluate`, asserting SHA-256 lossless event reconstruction and compliance with reviewed regression budgets.

## Wave 3 derived projection replay, compaction safety, and knowledge convergence (#1936, #1630, #657)

- **Derived-data replay & uniform journal suffix exemptions (`src/decapod/core/task_journal.rs`, `src/decapod/core/events.rs`, `src/decapod/core/todo.rs`, `docs/derived-data-and-replay.md`)**:
  - Centralizes `EXEMPT_SUFFIX_EVENT_TYPES_SQL` across `check_complete_suffix_for_task`, `record_changes`, `verify_with_budget`, and `checkpoint_with_gaps` so non-mutating `task.delegation.policy` and `task.delegation.reserve` audit events never trigger false `TASK_JOURNAL_INCOMPLETE_HISTORY` failures during paged verification or gap reconciliation.
  - Routes `events::{query,query_all_paged,actors}` and `todo::task_journal_verify` through `pool::global_pool().with_read` so read-only verification and stream reads coordinate under `StoragePool`'s per-database operation mutex alongside `DbBroker`/`events::append` writers, preventing APFS/POSIX `SQLITE_IOERR_LOCK` contention under concurrent compaction and writes.
- **Multi-stream keyset compaction & dry-run GC preview (`src/decapod/core/storage_compaction.rs`)**:
  - Replaces single-column `seq > ?1` cursors in `compact_historical_events`, `collect_event_embedded_component_keys`, and `logical_events_inventory` with composite `(seq > ?1 OR (seq = ?1 AND event_id > ?2)) ORDER BY seq ASC, event_id ASC` keyset pagination so shared `seq` values across distinct streams are never dropped across 256-row page boundaries, and exposes `gc_preview.unreferenced_components` in `compact_datastore_lossless` dry-run reports.
- **Provenance validation, keyset feedback/attestation reads & promotion firewall (`src/decapod/plugins/knowledge.rs`)**:
  - Paginates `read_attestations_and_feedback_on_conn` with `(seq, event_id)` keyset cursors and reconstructs payloads via `events::reconstruct_stored_payload` (removing the silent 2048-event ceiling and supporting `_ce_v1`/`_ce_raw` envelopes in both `resolve_context` and `knowledge_history`).
  - Extracts `is_valid_provenance` (including normal-component path confinement for `file:` sources) to exclude stored invalid provenance as `malformed_provenance` in `resolve_context`, and adds `ensure_promotion_source_active` (`PROMOTION_FIREWALL_BLOCKED`) in both `record_promotion_event` and `add_scoped_knowledge` (`procedural/` entries) to block promoting non-`active` or expired `knowledge` rows.
  - Added integration verification in `tests/derived_replay_1936.rs` (wired into `tests/core/core.rs` and `.config/build/decapod.BUILD.bzl`). Live hosted PostgreSQL/Propodus compaction execution and Dactyl cross-repo generated-history alignment remain externally verified boundaries.

## Phase 2 durability, lease fencing, and active-renewal custody invariants (#1892, #1935, #1934, #1763)

- **Active same-generation heartbeat custody preservation (`src/decapod/core/task_journal.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/validation_history.rs`)**:
  - `todo::heartbeat_claim_lease_at` / `todo::ensure_validation_lease_ttl(..., ValidationLeaseTtlMode::Renew)` extends `lease_expires_at` inside a single `task.lease_heartbeat` journal transaction (`append_checkpoint_with_ts`) sharing one authoritative timestamp `ts` so domain mutation and journal checkpoint monotonicity (`at >= old`) cannot skew across clock-second boundaries, while keeping `assignee`, `lease_generation`, `revision`, and `contract_digest` invariant.
  - `HistoricalTaskBinding::same_custody_authority` and `ValidationBinding::matches_custody_authority` / `verify_task_binding_current` preserve authoritative proof and `PublicationReadiness::verify_current` across active same-generation `todo.heartbeat` renewals (which advance `checkpoint_digest` without rotating custody), while rejecting expired leases (`TASK_LEASE_EXPIRED_OR_RELEASED`), lifecycle transitions (`TASK_LIFECYCLE_CUSTODY_CHANGED`), contract/revision mutations (`TASK_ADVANCED_DURING_VALIDATION`), assignee takeover/generation rotation (`TASK_CUSTODY_REACQUIRED`, `todo renew`, `PUBLICATION_CUSTODY_CHANGED`), or `VALIDATION_HISTORY_TASK_STALE`.
- **Transaction, advisory lock, projection, and Git crash-boundary invariants (`docs/durability-and-fencing.md`, `tests/lease_fencing_consistency_1935.rs`, `tests/crash_durability_1934.rs`)**:
  - Documents authoritative ordering across `claim` -> `heartbeat` -> `renew` -> `expire` -> `reclaim` -> `transfer`/`release` -> `proof` -> `publish`, single-SQLite `DbBroker` transactions (`PRAGMA journal_mode=WAL`), sidecar `.lock` non-unlinking (`StorageLock`), `workunits/*.json` recovery (`WORKUNIT_RECOVERY_REQUIRED`, `WORKUNIT_PROJECTION_CONFLICT`), and staged `.decapod/workspaces/.staging/` atomic publication (`workspace_lifecycle::reserve`).
  - `tests/lease_fencing_consistency_1935.rs` and `tests/crash_durability_1934.rs` (wired into `tests/core/core.rs` and `.config/build/decapod.BUILD.bzl`) exercise competing OS subprocesses, `SIGSTOP`/`SIGCONT` scheduling, `SIGKILL` crash barriers, and delayed-publication fences (`#1763`).

## Datastore and evidence encoding compatibility corpus & atomic ledger rollback (#1937)

- **Atomic backup & managed ledger rollback (`src/decapod/core/migration.rs`)**: `check_and_migrate_with_backup_report` checks `schema_upgrade_pending(&data_root)? || has_pending_compiled_migrations(decapod_root)?`, snapshots `GENERATED_VERSION_COUNTER`, `GENERATED_APPLIED_MIGRATIONS`, and `GENERATED_MIGRATION_CATALOG` via `snapshot_managed_migration_files` before `run_migrations`, and invokes `restore_managed_migration_files` alongside `restore_data_backup` on migration or `verify` failure. `create_data_backup` and `restore_data_backup` skip `is_migration_backup_entry` (`.migration_backup_*`) so stale crash backups are neither recursively copied nor destroyed.
- **Versioned encoding compatibility corpus (`tests/fixtures/migration/`, `tests/datastore_encoding_compat_1937.rs`, `tests/core/core.rs`, `.config/build/decapod.BUILD.bzl`)**: Registers `v1_pre_codec_store.sql`, `v2_stale_floor_0_141_0.sql`, `v2_current_accepted_store.sql`, `v2_task_transfer_bundle.json`, `additive_compatible.json`, `version_policy_vectors.json`, `malformed_vectors.json`, and `corpus_manifest.json` (`decapod.migration-compatibility-corpus.v1`) into both standalone `datastore_encoding_compat_1937` and `core_tests` Bazel/Cargo targets, proving lossless `v1` -> `v2` upgrade, `0.141.0` -> `0.144.2` floor restamp, `DCPLCM1\0` zlib compression (`storage_codec`), `_ce_v1`/`_ce_raw` round-trips (`events`), and fail-closed refusal across `storage_compaction` and `task_journal`.

## Wave 7 single-SQLite consolidation, lossless compaction, maintenance RBAC delegation, provenance knowledge, and TypeScript/Pi bindings (#1118, #1132, #1120, #1630, #1568, #657, #1277, #1711, #630, #1220, #1221)

- **Single-SQLite consolidation & legacy migration closure (`src/decapod/core/migration.rs`, `src/decapod/core/validate.rs`, `src/decapod/core/mentor.rs`, `src/decapod/plugins/feedback.rs`, `src/decapod/plugins/decide.rs`)**:
  - `migration::LEGACY_LOCAL_DATABASES` and `migrate_legacy_databases_into_single_datastore` now also migrate direct pre-consolidation sidecars (`health.db`, `policy.db`, `feedback.db`, `archive.db`) and dot-separated `broker.dedupe.db` alongside `broker_dedupe.db` idempotently into canonical `.decapod/data/decapod.db`.
  - `validate::collect_active_todo_handoff_comments` now reads active `task.comment` handoff entries from canonical `events::canonical_db_path(store_root)` (`decapod.db`) through `DbBroker::with_conn` (with read-only legacy `todo.db` fallback only when `decapod.db` is absent), removing the stale `todo.db`-only read path.
  - `feedback::schema()`, `decide::schema()`, and `mentor.rs` preference provenance now advertise `decapod.db` consistently rather than legacy sidecar filenames. Live hosted Neon/Propodus parity (`#1118`, `#1132`, `#1120`, `#1221`) and the pure-Rust no-SQLite-family engine cutover (`#1220`) remain explicitly tracked outside this local SQLite consolidation slice.
- **Lossless measured compaction surface (`src/decapod/core/storage_compaction.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`)**:
  - `storage_compaction::compact_datastore_lossless` runs through `DbBroker` on canonical `.decapod/data/decapod.db`, captures pre/post `DataCompactionByteSnapshot` metrics (`main_db_bytes`, `wal_sidecar_bytes`, `shm_sidecar_bytes`, `page_size`, `page_count`, `freelist_count`, `live_bytes`, `reclaimable_bytes`), supports side-effect-free `--dry-run` previews, runs `apply_v2_compaction_migration` + `gc_unreferenced_components`, executes SQLite `VACUUM` (`reclaim_pages_explicit`) strictly when `--reclaim-pages` is passed, and verifies pre/post logical event count and SHA-256 identity byte-for-byte. `backend = "cloud"` fails closed with `DATA_COMPACT_CLOUD_UNSUPPORTED` and reports `hosted_backend_status = "unavailable_local_only"`.
- **Maintenance RBAC `[agent_maintenance]` alias & Propodus migration `037` delegated grants (`src/decapod/cli.rs`, `src/decapod/core/db_maintenance.rs`)**:
  - `DecapodProjectConfig` accepts top-level `[agent_maintenance]` alongside `[governance.db_maintenance]` and `[maintenance]`; `effective_db_maintenance()` enforces single-section exclusivity and fails closed with `AMBIGUOUS_MAINTENANCE_POLICY` if more than one section is configured.
  - `db_maintenance::DELEGATED_GRANTS_CONTROL_OP` (`propodus_delegated_grants_v1`), `CloudDelegatedGrantStatus`, `fetch_cloud_delegated_grant_status`, `parse_cloud_delegated_grant_status`, and `#[must_use] evaluate_cloud_capability_with_delegated_grant` intersect canonical project policy, server-verified `CloudRepositoryAccessStatus`, and Propodus migration `037` (`#219`) grant generations (`revocation_generation`, `policy_generation`, `session_generation`) and monotonically narrowed `allowed_operations`.
- **Write-time knowledge attestation, supersession linkage, and outcome feedback (`src/decapod/plugins/knowledge.rs`)**:
  - `add_attested_knowledge` appends a `knowledge.write_attestation` event on `events::KNOWLEDGE` binding write-time `observed_source_sha256` and `content_sha256` for `file:` provenance. `resolve_context` reads bounded write attestations and retrieval feedback events (`read_attestations_and_feedback_on_conn`), classifies `source_attested_current` vs `source_changed_since_write` (preserving `not_captured_at_write` for legacy unattested rows), emits bounded `supersedes_id` on operative records without re-emitting superseded bodies, and surfaces `feedback_summary` + `"prior_retrieval_outcome_hurt"` caution ordering without self-promoting `helped` entries into binding authority.
- **TypeScript client binding, Pi harness extension & Darkmatter offline fixture (`bindings/typescript/**`, `packages/pi-decapod/**`, `tests/fixtures/darkmatter_readonly_snapshot.v1.json`)**:
  - `@decapodlabs/decapod-client` (`0.163.0`) implements `DecapodTransport` (`evalPrompt`, `orient`, `resolveContext`, `preflight`, `validateInference`, `validate`, `dataCompact`, `dbMaintenanceCapabilities`, `houseboatStatus`, `verifyDarkmatterSnapshot`, `rpc`), explicit `probeTransport` (`cli_process` fallback visibility), `classifyDecapodError`, and read-only `validateDarkmatterSnapshot`.
  - `@decapodlabs/pi-decapod` (`0.163.0`) implements `onPromptReceived`, `onContextResolve`, `onToolResult`, `beforeMutation`, `onSettlement`, `onResume`, and `beforeValidationAndAdmission` with explicit Decision Gate stops, transport visibility, and `outside_native_enforcement` classification. Native N-API npm publishing (`#1277`) and the dedicated `DecapodLabs/darkmatter` UI repo (`#1711`) remain tracked externally.

## Live Podman container-custody & Propodus Cloud Admin wire fixes (#1379, #1859, #1886, #1896)

- **Podman container runtime & signer relay wiring (`src/decapod/plugins/container.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/cloud_workspace.rs`)**:
  `build_docker_spec` appends `[image, "/bin/sh", "-c", script]` (4 elements) and sets `DECAPOD_WORKSPACE_IMAGE` and `DECAPOD_CONTAINER=1`; `prepare_container_signer_server` canonicalizes the socket parent directory, bind-mounts that dedicated private socket directory (excluding `/tmp` and `/private/tmp`), and splices `HostContainerSignerServer` `-v`/`-e` arguments at `spec.args.len().saturating_sub(4)` immediately before `image` so `podman run` / `docker run` bind-mount the socket directory instead of executing `-v` inside `crun`. `workspace::check_container_status` and `cloud_workspace` container admission detect Podman's `/run/.containerenv` marker alongside `/.dockerenv`, `CONTAINER_ID`, and `DECAPOD_CONTAINER=1`.
- **Propodus Wave 2+4 wire alignment & non-destructive error classification (`src/decapod/core/cloud_admin.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/error.rs`)**:
  `cloud_admin::{org_admins, org_recovery, policy_templates, org_upgrades}` serialize live Propodus `"operation"` verbs (`list`/`grant`/`revoke`, `status`/`initiate`/`confirm`/`cancel` with `recovery_request_id`, `audit_list`/`export`/`import`/`delete`, `status`/`schedule`/`approve`/`cancel`) rather than `"action"`. `cloud_client::admin_transport_error` restricts `MutationOutcome::Uncertain -> CloudAuthStatus::OutcomeUnknown` to `mutating == true` so read-only `decapod cloud orgs` probes preserve structured `billing_not_configured` for `is_benign_billing_probe_error`, and `diagnostic_for_status_code` maps `"invalid_request"` to `CloudAuthStatus::ActionRequired` (`CloudAuthErrorCode::InvalidRequest`) so `account_result` does not transition a valid human session into `RestartRequired` on HTTP 400.

## Execution telemetry projection, MCP custody verification, and gate/resilience verification (#1095, #872, #1763, #1367, #1772, #1774, #1024)

- **Deterministic execution telemetry (`src/decapod/core/observability_projections/telemetry.rs`, `src/decapod/core/observability_projections.rs`, `src/decapod/core/observability_projections/server.rs`)**:
  `project_execution_telemetry` composes `project_activity_timeline`, `load_raw_governance_json_readonly`, and read-only governance/spec byte sizing under `capture_observation_with`, delegating pure aggregation to `aggregate_telemetry_samples`. Bucket keys derive deterministically from `epoch_secs / bucket_seconds * bucket_seconds` (or explicit `unbucketed:no_timestamp`), every string passes through `core::trace::redact_string` (emitting `secret_redacted` findings on match), duplicate `event_id`s emit `duplicate_event_id`, mismatched `task_id` / `expected_head_sha` emit `mismatched_task_join` / `mismatched_source_join`, self-declared passes without independent verification emit `uncorroborated_declared_claim` and never increment `verified_useful_work_numerator`, and unavailable metrics (`human_attention_denominator`, `unnecessary_questions_observed`, `active_human_seconds`, `context_tokens_observed`, `elapsed_ms_observed`) remain `None` and listed in `missing_measurements`. `expected_repo_id` mismatches fail closed with `CROSS_SCOPE_DENIED`.
- **Real MCP session and worktree custody binding (`src/decapod/cli.rs::McpCommand::Serve`, `src/decapod/lib.rs::run_mcp_command`)**:
  `decapod mcp serve` retains `read_only_session = true` by default. When `--allow-mutations` is explicitly supplied, `run_mcp_command` sets `read_only_session = false`, authenticates `DECAPOD_AGENT_ID` + `DECAPOD_SESSION_PASSWORD` via `verify_strict_local_agent_session(&project_root, &main_root, ...)`, and sets `in_managed_worktree` strictly from `core::workspace::get_workspace_status(&repo_root)` (`ws.git.in_worktree && !ws.git.is_protected && ws.can_work`), ensuring CLI/RPC gate parity in `McpServer::handle_tools_call("decapod_governed_mutate")`.
- **Conformance, polyglot reconciliation, and empirical study suites (`tests/agent_interop_conformance.rs`, `tests/observability_projections.rs`, `tests/init_reconciliation.rs`, `tests/gate_admission_and_resilience.rs`, `docs/conformance/observed-interop-receipts-v0.163.md`, `docs/studies/`, `docs/research/host-outcome-pilot/wave7-host-activation-2026-11-22.md`)**:
  Adds end-to-end black-box tests binding real candidate binary SHA-256 and MCP stdio transcripts into `ObservedConformanceReceipt`, polyglot Cargo/Node/Go/Python/mixed-monorepo `init` reconciliation + non-mutating `--dry-run`, TOCTOU head/base movement refusals (`PUBLICATION_MATERIAL_BASE_CHANGED`), multi-process cold-context handoff recovery & `ReplayLedger` deduplication, and constitution relevance/binding negative controls alongside versioned real-host and independent-reviewer study records.

## DPoP device session gateway & `dactyl-db 0.19.0` Cloud Admin architecture (#1878)

- **Repository-scoped DPoP sidecar custody & operational session upgrade (`src/decapod/core/cloud_session.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_dpop.rs`, `src/decapod/core/dactyl.rs`)**:
  `SessionGuard` persists a separate, binding-verified `device_session.json` (`DeviceSessionRecord`) alongside human `state.json` via `device_session`, `replace_device_session`, and `clear_device_session` (cleared on `clear_for_restart` and matching `record_rejected_credential`). `cloud_client::resolve_operational_session` upgrades authenticated human sessions during `connect` and `connect_control`: reusing valid cached `dpc_at_` sidecars, rotating expiring `dpc_rt_` tokens via `refresh_device_session_with_connector` (`AccountOperation::DeviceRefresh`), exchanging sessions with existing Ed25519 keys via `exchange_device_session_raw` (`AccountOperation::DeviceSession`), or performing challenge-response enrollment via `enroll_device_raw` (`AccountOperation::{DeviceChallenge, DeviceEnroll}` with `DeviceDpopSigner::from_arc_with_audience`). `DactylBridge` activates `.with_device_gateway()` and `cloud_dpop::request_proof_signer_for_bearer` whenever a `dpc_at_` bearer or `DECAPOD_CONTAINER_SIGNER_SOCKET` is present, while `with_admin_session`, `projects`, `status_live`, and `devices` enable `.with_device_gateway()` so Dactyl `0.19.0`'s `RequestAuthPolicy::human_bearer()` keeps human-bearer admin calls free of DPoP headers and rejects `dpc_at_` tokens preflight.
- **`dactyl-db 0.19.0` six new `AccountOperation`s, staged custom origin & provenance (`src/decapod/core/cloud_admin.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/error.rs`, `src/decapod/core/container_signer.rs`)**:
  `cloud_admin` adds `enroll_repository` (`AccountOperation::RepositoryEnroll`), upgrades `billing limits` to `AccountOperation::ResourceLimits` (with graceful `NotFound` fallback to legacy `AccountOperation::Status`), and adds `org_admins` (`OrgAdmins`), `org_recovery` (`OrgRecovery`), `policy_templates` (`PolicyTemplates`), and `org_upgrades` (`OrgUpgrades`). `account_call_with_provenance` attaches bounded non-secret `EffectProvenance` summaries (`origin_bound`, `tls_authenticated`, `request_id`, `decision_ref`, `reason_code`) from `CloudResponseMetadata::provenance()`. `cloud_client` adds opt-in `DECAPOD_CLOUD_FIRST_PARTY_ORIGIN=1` (`FIRST_PARTY_CLOUD_ORIGIN`), `canonical_auth_url`, `canonical_repository_url`, `list_device_keys_with_connector` (`DeviceKeys`), `list_device_sessions_with_connector` (`DeviceSessions`), and expands `CloudAuthErrorCode` + `diagnostic_for_status_code` for Dactyl `0.19.0` problem, DPoP, grant-narrowing, paid-seat, concurrency, and tenant-lifecycle codes. `container_signer::is_container_allowed_cloud_operation` admits `/cloud-control` alongside `/cloud-query` and `/cloud-batch` while continuing to deny every onboarding, device, billing, and admin endpoint.

## Modular agent interoperability engine (`src/decapod/core/agent_interop.rs`, #870–#878, #1715–#1718, #1724, #1725, #1733, #1735)

- **Four-plane envelope, replay/authority isolation, drift & observed receipts (`src/decapod/core/agent_interop.rs`)**:
  - `GovernanceEnvelopeV1` (`PlaneVersions`, `IntentPlane`, `AuthorityPlane`, `EvidencePlane`, `OutcomePlane`) is evaluated by `import_external_envelope` against `LocalTrustPolicy` and `ReplayLedger`, enforcing major plane version checks, unknown mandatory extension refusal, safe sorted omission of unknown optional extensions, envelope SHA-256 verification, URL/path ambiguity rejection, cross-repo/tenant/recipient isolation, replay/retired-run protection, raw receipt byte verification (rejecting summary fiction and mutated bytes), producer trust checks, freshness (head/base/tree/epoch/lease/expiry/newer failure), delegation narrowing, exact approval parameter binding, environment-tamper & contiguous history checks, and process-vs-outcome separation. `imported_authority_granted` is unconditionally `false`.
  - `project_decision_disposition` provides a read-only projection onto `DecisionDisposition::{Admit, RepairRequired, AuthorityRequired, Reject}` while preserving `EvaluationTransportState::{Invalid, Unknown, Unavailable}` distinct from admission and refusing scope-widening repairs.
  - `check_dispatcher_authorization_drift` audits `interop::builtin_manifest()` against `interop::RPC_OPS`, actual `rpc_op_bypasses_session` entry guards, and read-only profile allowlists in both directions. `project_manifest_with_receipt` binds `ObservedConformanceReceipt` to binary SHA, source commit, schema/profile version, transport, producer trust class, raw evidence digests, and TTL before promoting capabilities from `NotRun` to `Verified`/`Failed` (or `Stale` on mismatch/expiry).
- **Bounded transport adapters (`src/decapod/core/agent_interop/mcp.rs`, `src/decapod/core/agent_interop/a2a.rs`)**:
  - `mcp::McpServer` runs a finite stdio JSON-RPC 2.0 loop (`serve_stdio`) supporting JSONL and `Content-Length` framing, unique-key JSON parsing (`core::json::unique_value`), strict frame/response byte caps, MCP protocol version negotiation (`2025-03-26`, `2024-11-05`), secret/rubric/traversal denial on `resources/read`, read-only vs session/worktree-gated `tools/call`, and conflict-safe host config merge/removal (`generate_mcp_host_config`, `merge_mcp_host_config`, `remove_mcp_host_config`).
  - `a2a::{builtin_agent_card, validate_a2a_handoff}` advertises only executable local governance skills with explicit `A2aConformanceLayers` separation and validates `A2aHandoffEnvelope` against `LocalHandoffContext` without importing remote authority.
- **Offline registry, skill compiler, manifest compiler, composition, rule evaluator & overlap classifier (`src/decapod/core/agent_interop/registry.rs`, `src/decapod/core/agent_interop/rules.rs`)**:
  - `registry::CapabilityRegistry` validates SPDX licenses, verified provenance, SHA-256 content digests, prompt-injection cleanliness (`scan_markdown_for_injection`), and acyclic dependency/conflict graphs offline. `select_skills_and_compile_bundle` enforces relevance thresholds, conflict precedence, and `token_budget`, paired with `evaluate_skill_ab_fixture`. `compile_harness_manifests` runs `detect_contract_policy_conflicts` before emitting reproducible entrypoints and `SourceMapEntry` records. `compose_fragments` enforces `PrecedenceTier` ordering, blocks invisible bidi/zero-width and injection patterns, and requires human review on authority/tool expansion. `harness_compatibility_matrix` and `generate_harness_package` cover all 6 harnesses honestly with `live_host_verified: false`.
  - `rules::coding_rule_taxonomy_matrix` covers all 8 required domains plus documented rejected proposals with zero third-party product names. `evaluate_rule_applicability` enforces `RuleArtifactKind::CanonicalSource`, `RuleAuthorityTier` precedence, policy immutability, expiry, injection/escalation rejection, and honest `no_rule_justified` empty selection. `classify_task_overlap` and `evaluate_combined_integration` implement all 6 semantic overlap states and deny publication when a clean textual merge fails combined integration proof.

## Read-only observability projections and hardened HTTP transport (#860, #874, #1712-#1714, #1719-#1720, #1723, #1727-#1728, #1730-#1732)

- **Observability projection core (`src/decapod/core/observability_projections.rs` and submodules)**:
  - `snapshot.rs` (`#1714`, `#1727`, `#1728`): `capture_observation_with` takes pre-read and post-read `CaptureMark`s across Git HEAD (`git --no-optional-locks rev-parse`), Git index SHA-256, `.decapod/governance.json` SHA-256, and SQLite (`db::db_connect_readonly_bounded` with `PRAGMA query_only = ON`, `PRAGMA data_version`, `MAX(seq)`, `COUNT(*)`), producing `ObservationSnapshot` with honest `atomicity = "best_effort_double_read"` and `SnapshotConsistency` flags. `enumerate_live_workspace_inventory` enumerates staged/unstaged/untracked/renamed/deleted changes with exact SHA-256 hashes and secret/symlink/binary/case-collision flags; `read_source_anchor` and `verify_anchor_freshness` enforce component-wise `O_NOFOLLOW` repo containment and bind slices to file SHA-256.
  - `specs.rs` (`#1712`, `#1720`): `project_specs_and_governance` projects `.decapod/managed/specs/*`, `.manifest.json`, `.decapod/governance.json` intent lineage (`original_intent` vs `refined_intent`), active claims, `ValidationReceipt::validate_integrity()`, read-only SQLite objectives, `intent -> task -> spec -> implementation -> receipt` traversal edges, and `inspect_spec_text_security` flags.
  - `timeline.rs` (`#1713`): `project_activity_timeline` composes trajectory loops (`TrustClass::Declared`), witnessed native runner records from `trajectory::path::Judgment` (`TrustClass::Witnessed`), bounded SQLite event pages via `projection_budget::project_events_read_only`, Git commits, and validation receipts. `verify_trajectory_integrity` and `verify_observed_path_chain` inspect raw `.decapod/governance.json` even on tampered hashes to detect `TRAJECTORY_HASH_MISMATCH`, `MISSING_INITIAL_LOOP_ATTEMPT`, `NON_CONTIGUOUS_LOOP_ATTEMPTS`, `FORGED_OR_DANGLING_CUSTODY_LINK`, `WITNESSED_PATH_BROKEN_CHAIN`, and `FORGED_VALIDATION_RECEIPT`.
  - `workspace.rs` (`#860`, `#1723`): `project_workspace_observation` and `classify_workunit_activity` compute deterministic `WorkunitActivityCategory` states (`Active`, `Waiting`, `Blocked`, `Drifting`, `Completed`, `Abandoned`) with typed `allowed_transitions()`, `fleet_coord::detect_fleet_overlaps` contention, `StatusAuthorityClass` (`Authoritative` vs `StaleInput` vs `Inferred`), `WorkspaceEvolutionRecord`, bounded worktrees via `projection_budget::project_worktrees_read_only`, and shared human rendering via `render_workspace_human`.
  - `validation_plan.rs` (`#1730`), `pr_manifest.rs` (`#1731`), `provenance.rs` (`#1732`): `project_validation_plan` evaluates rules across all four `RuleAuthority` classes, surfaces missing requirement mappings (`R3` dropped in decomposition), separates `local_checks` from `joint_integration_checks` (`clean_merge_does_not_prove = true`), and runs union-find `evaluate_constraint_relations` to detect global contradictions (`A=B, B=C, A!=C`). `project_pr_manifest` separates prospective PR `agent_intent` from `provider_state` and detects `PrDriftFlag` conditions. `project_context_provenance` reads `.decapod/data/traces.jsonl` strictly read-only, links `intent_id`/`intent_revision`, strips raw prompts and private reasoning keys, and rejects cross-scope repo queries.
  - `server.rs` (`#1719`, `#1720`): `serve_observe_http` / `serve_observe_on_listener` expose `GET /observe/v1/*` and allowlisted read-only `POST /rpc/v1` (`ALLOWLISTED_OBSERVE_RPC_OPS`) over `http_transport::serve_on_listener` with `read_only_only = true` and `ReadProjectionAccessPolicy`.
- **Hardened HTTP RPC transport & bounded subprocess stdin (`src/decapod/core/http_transport.rs`, `src/decapod/core/bounded_process.rs`, `src/decapod/lib.rs`)**:
  - `bounded_process::BoundedCommand::bounded_capture_with_stdin` adds nonblocking stdin delivery inside the Unix process-group poll loop so `lib.rs::http_rpc_handler_with_limits` terminates stalled (`504 rpc_timeout_unknown_outcome`) or oversized (`502 rpc_output_limit_exceeded`) child RPC processes cleanly and reaps owned descendants.
  - `http_transport::serve_on_listener` enforces constant-time Bearer comparison (`verify_bearer_token`), `Origin`/`Host` loopback validation (`validate_origin_and_host`), request-bound idempotency (`compute_request_binding_digest` -> `409 idempotency_conflict`), finite entry and byte bounds (`max_cache_entries`, `max_cache_bytes` -> `503`), explicit `ReplayContract`, uncertain-outcome non-replay (`409 unknown_outcome_reconcile_required`), and `max_requests` (`INV-DAEMONLESS`).

## Governance ledger, clarity validator, historical exceptions, and formal obligation cores (#1083, #1084, #1093, #1097, #1365, #1468, #1569, #1691, #1726, #1729, #1761, #1762, #1768, #1907)

- **Escalation-admissibility templates & constitution (`src/decapod/core/assets.rs`, `assets/constitution.json`)**: `template_agents()` and `agent_entrypoint_body()` align Golden Rules 1, 3, and 9, Pre-Inference Governance, and Operating Notes with bounded reflection/escalation admission (`#1691`), and `assets/constitution.json` updates all 16 routing-pass directives plus `interfaces/PROCEDURAL_NORMS` while leaving historical entrypoint fixtures intact.
- **Accepted-policy `main_merge` & anti-widening gates (`src/decapod/cli.rs`, `src/decapod/core/effective_grant.rs`, `src/decapod/core/validate.rs`, `src/decapod/lib.rs`)**: `GovernanceConfig.main_merge` defaults to `false` (`skip_serializing_if = "is_false"`), is preserved during init refresh (`existing_main_merge`), and is guarded against candidate widening in `effective_grant::check_candidate_policy_widening`, `validate::validate_project_config_downgrade_check`, and `lib.rs::run_validate_command` (`POLICY_SELF_AUTHORIZATION_REJECTED`).
- **Offline historical exceptions & semantic integrity (`src/decapod/core/governance_document/historical_exception.rs`, `src/decapod/core/governance_document/semantic_integrity.rs`, `src/decapod/core/governance_document.rs`)**: `verify_historical_exceptions` verifies Ed25519 signatures via `ring::signature::ED25519` strictly against accepted-base `.decapod/historical-exception-signers.json` (rejecting candidate trust roots, replay, revocation, expiry, commit/tree/obligation drift, and conflicting authority) while keeping `history_proven = false`. `validate_semantic_governance_integrity` and `detect_governance_theater_diff` enforce substantive `plan`/`claims` bindings beyond `todo_ids`.
- **Modular obligation ledger, clarity validator, and formal obligation adapter (`src/decapod/core/obligation_ledger.rs`, `src/decapod/core/artifact_clarity.rs`, `src/decapod/core/formal_obligations.rs`)**:
  - `obligation_ledger.rs`: `derive_obligation_ledger` (`#1084`, conservation/consistency/proof + async effect states), `StagnationTracker` (`#1083`, prose-immune governed fingerprint + compaction serialization + provider-wait distinction), `verify_outcome_claim_anchor` (`#1729`), `build_completion_report_4d` (`#1726`), `ApprovalLedger::authorize_and_consume` (`#1761`), `evaluate_trusted_grader` (`#1762`), `evaluate_root_conservation` (`#1768`), `evaluate_main_merge_authorization` (`#1468`), and offline harnesses for `#1095`, `#1772`, `#1774`, and `#1796`.
  - `artifact_clarity.rs`: Zero-LLM deterministic mechanical clarity & controlled-English validator (`ste-lite`, `ste-strict`, `custom`) with canonical Decapod terminology table (`#1097`, `#1365`), skipping code spans/fences and human prompts while setting `formal_asd_ste100_compliance = false`.
  - `formal_obligations.rs`: Opt-in (`enabled = false` default) Lean/Kani/Verus transcript and hole verifier (`verify_formal_obligation`, `compute_runner_attestation`) plus `CapacityAccountingState` proving conservation across allocate/arm/settle/abort/indeterminate/timeout/restart/reconcile transitions (`#1907`).

## Maintenance RBAC, logical legacy TODO recovery, read-only analysis, and pre-build/workspace diagnostics (#1568, #1657, #1279, #1071, #1064, #1047)

- **Governed WAL checkpoint & config resolution (`src/decapod/core/db_maintenance.rs`, `src/decapod/cli.rs`)**: Adds `DbMaintenanceCapability::WalCheckpoint` (`db.wal.checkpoint`, `MaintenanceAuthorityTier::ProjectMaintenanceOptIn`, opt-in outside `DEFAULT_SAFE_ALLOWLIST`) and `run_maintain_wal_checkpoint`, acquiring a bounded `StorageLock::Shared` and executing `PRAGMA wal_checkpoint(PASSIVE)` via Dactyl's write path (`Connection::execute`) without deleting WAL/SHM sidecars so Dactyl's `sqlite3_stmt_readonly` read safeguard stays enforced (reporting `null` for `busy`, `log_frames`, and `checkpointed_frames` instead of fabricated zeros). `DecapodProjectConfig::effective_db_maintenance` resolves `[governance.db_maintenance]` or top-level `[maintenance]` and fails closed with `AMBIGUOUS_MAINTENANCE_POLICY` if both are set.
- **Non-empty legacy TODO inspection, export, quarantine & journaled import (`src/decapod/core/legacy_todo_recovery.rs`, `src/decapod/core/todo.rs`)**: `inspect_logical_state` reads bounded temporary snapshots (`MAX_LOGICAL_ROWS = 10_000`) to classify `logically_equivalent` vs `divergent` stores against canonical `tasks`. `write_export_bundle` writes private `create_new` JSON exports; `--quarantine` hard-links to `todo.db.legacy-recovery-v1.archive` and retires `todo.db` without mutating `decapod.db`; `--import-missing` archives `todo.db` first, rejects any conflicting ID (`LEGACY_TODO_CONFLICT_BLOCKED`), inserts missing rows + `task.add` events + `task_journal::record_changes` inside one atomic `BEGIN IMMEDIATE` transaction, and verifies `task_journal::verify_with_budget` before unlinking `todo.db`.
- **Early-dispatch read-only repository analyzer (`src/decapod/core/analyze.rs`)**: `OperationClass::{AnalyzeReadOnly, GovernedChange}` separates epistemic reads from governed mutations. Dispatched directly alongside `Command::Eval` in `src/decapod/lib.rs` before store/session/migration startup, `analyze_repository` walks directories deterministically under `(max_files, max_bytes, timeout_ms)`, skips symlinks and sensitive filenames, scans instruction files via `agent_eval::evaluate_prompt`, observes git via `GIT_OPTIONAL_LOCKS=0`, infers strictly evidence-backed `draft` capabilities, and redacts output via `core::trace::redact`.
- **Workspace effective-state, publish dry-run/modes, and pre-build structural checks (`src/decapod/core/workspace_diagnostic.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/workspace_publication.rs`, `src/decapod/core/pre_build_validate.rs`)**: `workspace_diagnostic::inspect` surfaces top-level `dirty_files` and deduplicated `next_actions` and detects candidate `[maintenance]` edits as proposals; `workspace::plan_workspace_publish` and `workspace_publication::{classify_remote_divergence, is_governance_only_path, ensure_and_verify_pr_for_target}` enforce `--pr`, `--branch`, `--mode governance-only`, `--dry-run`, and non-forced divergence decision gates; `pre_build_validate::evaluate` performs early read-only schema/governance/specs/entrypoint checks with `scope = "pre_build"` and `publication_ready = false`.

## Multi-organization Cloud parity matrix and organization overlay stack (#1895, #877)

- **Parity matrix & tenant isolation verification (`#1895`)**: `src/decapod/core/cloud_parity_matrix.rs` defines the versioned `decapod.cloud-parity-matrix.v1` inventory comparing `local` SQLite and `cloud` storage/governance behavior across task/event/CAS ordering, custody and leases, authorization-scoped transitions, commit/policy-bound evidence, and Cloud-unsupported operations. It exposes CLI (`decapod capabilities parity`) and read-only RPC (`interop.cloud_parity`) projections without touching local SQLite. `tests/cloud_tenancy_parity_1895.rs` exercises these invariants against a local simulated Cloud gateway backed by two isolated backend stores; live hosted Dactyl/Supabase/Propodus clusters remain outside offline cargo test execution.
- **Four-layer constitution resolution (`#877`)**: `src/decapod/core/org_overlay.rs` resolves `OrganizationOverlayConfig` (`DeclaredContextConfig.organization_overlay` in `src/decapod/cli.rs`) and `OrganizationOverlayBundle` (`decapod.org-constitution-overlay.v1`), computing `OverlayTrustState`, `OverlayFreshnessState`, and `AuthorityChainProvenance`. `src/decapod/core/assets.rs` (`canonical_override_id`, `raw_project_override_entries`, `resolved_override_evidence`, `get_merged_doc`) blends layers 1–3; `src/decapod/core/docs.rs` (`resolve_scoped_context`) projects non-authoritative Layer 4 context; `src/decapod/core/context_capsule.rs` (`DeterministicContextCapsule.authority_chain`) binds provenance hashes while preserving legacy hash stability when `authority_chain` is `None`; and `src/decapod/core/context_bundle.rs` (`build_bundle`, `validate_bundle`, `contains_private_policy_leak`) strips and rejects `organization_private` policy text leaks (`ORG_OVERLAY_PRIVATE_LEAK_REJECTED`).

## First-class Decapod Cloud administrative core (`src/decapod/core/cloud_admin.rs`, #1896, #1836, #1835, #1877)

- **Admin control-plane boundary (`src/decapod/core/cloud_admin.rs`, `src/decapod/core/cloud_client.rs`)**:
  `cloud_client::with_admin_session` acquires `CloudConnector` (via `acquire_with_metadata` using `discover_with_metadata`), enrolled DPoP signer, and repository-scoped `SessionStore` bearer without initializing `.decapod/data/decapod.db`, reconciles `AuthRequired | Revoked` via `account_result`, and threads `CloudMetadataWarning`s from both discovery and per-request `CloudResponseMetadata`. All five handlers (`cloud_admin::{orgs, members, invites, identity, billing}`) execute exclusively over `dactyl_db::AccountOperation::{Register, Status, Manage, Portal}` (`--no-default-features` builds keep compile-time feature parity and fail closed via `selected_origin()`).
- **Slot-to-UUID seat resolution & orthogonal billing probing (`cloud_admin::{orgs, members}`)**:
  `orgs` merges `AccountOperation::Status` (`organizations`, `projects`) with admin-gated `AccountOperation::Manage` (`action = "status"`) to obtain `active_paid_repositories` / `paid_repo_count` while treating unconfigured billing probes benignly and preserving `OutcomeUnknown`/`AuthRequired`/`Revoked`/`MfaRequired` failures. `members assign` and project-scoped `members revoke-seat` resolve `--slot <n>` across cursor-paginated `AccountOperation::Register` (`operation = "members"`, integer `after` cursor) to an active verified `account_id`, failing closed on pending slots before dispatching `AccountOperation::Manage` (`action = "assign" | "revoke"`).
- **Compact diagnostic & error taxonomy (`src/decapod/core/error.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_todo_operation.rs`)**:
  Adds `CloudAuthStatus::OutcomeUnknown` (mapped to `FailureKind::Transport`) and 1-byte `CloudAuthErrorCode` inside `CloudAuthDiagnostic` (keeping `DecapodError` under the 128-byte `clippy::result_large_err` budget while emitting snake_case `error_code`). `cloud_client::admin_transport_error` separates read transport failures (`Offline`) from mutating post-send uncertainty (`MutationOutcome::Uncertain`, `outcome_unknown`, transport/timeout/unavailable -> `OutcomeUnknown`) and handles `dactyl-db 0.18.0`'s redacted HTTP 403 `Authorization` errors on AAL2-gated operations via `bearer_aal2_claim` (`MfaStepUpRequired` when bearer JWT lacks `"aal":"aal2"` or is opaque; `AdminRequired` when `"aal":"aal2"` is present). `status_live` and `cloud_admin::billing` both classify `"overage_cap_exhausted"` in `spend_cap_warning`.

## Effective operation grants and cumulative delegation accounting (#1905, #1893)

- **Deterministic composition & canonical path algebra (`src/decapod/core/effective_grant.rs`)**:
  `PathPattern` and `ScopeAllowanceSet` normalize repository-relative paths/globs (`RepoWide`, `DirPrefix`, `DirImmediate`, `Exact`) with strict ambiguity rejection in `parse_scope_spec` (no silent fallback on malformed clauses, `..`, backslashes, mid-path `**`, or unsupported wildcards). `compose_layers_order_independent` performs commutative, associative intersection over allowances/operations/resources, union over denials (`reduce_subsumed_patterns`), `min` over budgets and expirations, and exact recipient/policy/repo bindings. `evaluate_effective_grant` reuses `db_maintenance::resolve_repository_policy`, `plugins::policy` (`eval_risk`, `actor_trust_level_on_conn`, `required_trust_for_operation`, `trust_level_to_int`, `check_approval_on_conn`, `has_live_scoped_approval_on_conn`, `exact_target_approval_ids_on_conn`), `fleet_coord::lease_state`, `GatekeeperConfig::from_repo_config`, and `plan_governance::load_plan` without persisting any flattened mutable permission cache.
- **SQLite event-backed delegation & cumulative shared-parent budgets (`src/decapod/core/effective_grant.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/task_journal.rs`)**:
  Delegation policies (`task.delegation.policy`) and child reservations (`task.delegation.reserve`) are recorded in `events::TODO` without changing SQLite table DDL (`tests/datastore_contract.rs`). `record_delegation_policy_on_conn` rejects widening relative to ancestor tasks (`GRANT_DELEGATION_WIDENING`, `GRANT_DELEGATION_DEPTH_EXCEEDED`), `reserve_delegation_budget_on_conn` inside `claim_task_with_lease_local` enforces cumulative sibling budgets atomically (`CUMULATIVE_DELEGATION_BUDGET_EXCEEDED`), and `transition_child_reservations_on_conn` marks reservations `Consumed` on `todo done` and `Released` on `todo release`/`archive`.
- **Boundary enforcement & guidance hygiene (`src/decapod/core/workspace.rs`, `src/decapod/plan_governance.rs`, `src/decapod/core/scaffold.rs`)**:
  `enforce_task_operation_if_delegated` and `enforce_workspace_publish_grant` bind `todo.done`, `todo.handoff`, `workspace.ensure`, `plan.execute`, and `workspace.publish` (`collect_candidate_changed_files`) to `EffectiveOperationGrant` and candidate-policy widening detection (`detect_candidate_policy_widening`). Non-filesystem task policy targets (`task.*`/`todo.*` with `--path <task_id> --task-id <task_id>`) resolve exact `derive_fingerprint` approvals without misclassifying task IDs as repository paths. Maintainer-only development entrypoint-version-drift override text is excluded from `.decapod/managed/specs/OPERATIONS.md` while runtime config validation remains preserved in `entrypoint_integrity/history.rs`.

## Composed service capability contracts & validation boundary (#1906)

- **Versioned schema & core evaluator (`assets/schemas/capability-contract.schema.json`, `src/decapod/core/capability_contract.rs`)**:
  Defines `CapabilityContract` (`decapod.capability-contract.v1`), `ServiceInterfaceDescriptor`, `AcceptedCapabilityPolicy`, `EvidenceObservation`, `CompositeExecutionTrace`, and `CompatibilityReport` (`decapod.capability-compatibility-report.v1`). `validate_contract_schema` and `evaluate_composed_capability` enforce required schema/error/auth/idempotency/negative-case/provenance invariants, compare Dactyl and Propodus interface descriptors against pinned Decapod expectations, and verify candidate contracts against `AcceptedCapabilityPolicy` (`repo_accepted_policy` from main/host baseline).
- **Composite consequence evaluator (`evaluate_consequence_trace`)**:
  Distinguishes `CompositeConsequenceState::{Prepared, Observed, Held, Compensated}`, enforces prestate CAS checks (`PrestateDriftAfterPreparation`), aggregate shared-capacity checks (`SharedInvariantViolation`), async settlement (`UnresolvedAsyncConsequence`), severed-ack containment (`SeveredAckBlindReplayAttempt`), and admissible compensation (`task.release` with `FaultErasedByCompensation` / `UnsupportedCompensation` guards).
- **Multi-repository fixture & validation gate (`run_compatibility_fixture_suite`, `src/decapod/core/validate.rs::validate_composed_capability_contract`)**:
  `run_compatibility_fixture_suite` exercises negative and repaired traces for every falsifier in `#1906`. `validate_composed_capability_contract` leaves local repositories without `.decapod/contracts/capability_contract.json` unaffected while failing closed (`CAPABILITY_CONTRACT_DRIFT`) when an explicit contract file drifts from accepted host policy, drops required negative cases, or self-certifies.

## Operational reliability fixes (#1881, #1837, #1884, #1838)

- **Pre-build backup policy gate & `.decapod/backups` staging (`src/decapod/core/workspace.rs`)**:
  Local `ensure_workspace` invokes `container_snapshot_policy_blocker` (`db_maintenance::resolve_canonical_policy` + `evaluate_capability_decision(DbMaintenanceCapability::Backup)`) before `acquire_registered` / `build_workspace_image`, returning a `pending` `WorkspaceStatus` with `BlockerKind::Unauthorized` (`WORKSPACE_CONTAINER_SNAPSHOT_DENIED`) when denied. Authorized `container_workspace_launch_command` creates `.decapod/backups/container-store.XXXXXX` with symlink refusal (`test ! -L .decapod && test ! -L .decapod/backups`) and `mkdir -m 700`, cleaning the temporary directory on exit/signals.
- **Same-generation task heartbeat (`src/decapod/core/todo.rs`, `src/decapod/core/task_journal.rs`, `src/decapod/core/trajectory/execution.rs`, `src/decapod/core/mentor/reflection.rs`, `src/decapod/core/validation_history.rs`)**:
  `todo::heartbeat_claim_lease` journals `"todo.heartbeat"` (`task.lease_heartbeat`) without incrementing `revision` or `lease_generation` when the current active holder extends `lease_expires_at` (`now + lease_secs > previous_secs`), and `ensure_validation_lease_ttl` (`ValidationLeaseTtlMode::Renew`) delegates to `heartbeat_claim_lease` bound to the observed `lease_generation`. `task_journal::check_heartbeat_step` validates strict monotonic extension (`at < old && old < next`) with identical remaining projection fields, records `heartbeat_anchors`, and permits `"todo.heartbeat"` transitions inside `check_validation_binding` while preserving `#1892` stale subcodes (`TASK_ADVANCED_DURING_VALIDATION`), for all non-heartbeat transitions. `todo::capture_execution_custody_binding` (used by `trajectory/execution.rs::capture_once` and `mentor/reflection.rs::custody`) binds to the pre-heartbeat `heartbeat_anchor` expiry while still verifying live expiration.
- **Shared read-only toolchain hashing (`src/decapod/core/native_proof.rs`)**:
  `measure_readonly_toolchains` parameterizes `measured_toolchain_inputs` over a `FnMut(&Path) -> io::Result<String>` closure and caches `PathBuf -> digest` within a single `capture_readonly_identity` invocation while keeping independent execution checks live-measured.
- **Child-isolated Podman fixture (`tests/unit/plugins/container_tests.rs`)**:
  Writes the executable fixture in a waited `/bin/sh` child before `chmod 0o755`, preventing inherited writable file descriptors across parallel test threads.

## Portable policy-transition carriers and unified target-map checks (#1833, #1832)

- **Portable approval verification (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/repository_profile.rs`)**:
  `transition_approval::{ApprovalInput, verify_signed, verify_cloud, approve_cloud, cloud_backend, git_object}` provides independent transition carriers under `repository_profile::verify_accepted_transition`. `verify_signed` reads `.decapod/repository-policy-signers.json` exclusively from the accepted base Git commit (`{base}:.decapod/repository-policy-signers.json`) and verifies an Ed25519 signature (`ring::signature::ED25519`) over `["decapod.repository-policy-approval.v1", key_id, transition_id, issued_at, expires_at]` within a 24-hour maximum lifetime (`MAX_APPROVAL_SECONDS = 86_400`). Under Cloud backends (`supabase-cloud`), `cloud::approve` and `cloud::verify` call `propodus_governance_v1` (`authorize_exception` / `verify_decision`) via `cloud_client::connect_control` and `repo_identity::resolve_repository_identity`, checking `project_id`, `decision_id`, `capability = "governance.exception.authorize"`, `obligation_id`, `base_commit`, `candidate_commit`, `affected_commit`, `tree_oid`, `current_generation_matches`, `authority_basis`, and expiration timestamps. Local checkouts continue reading the canonical main `.decapod/data` ledger while `has_active_policy_transition_approval` rejects any tracked `.decapod/data` (`POLICY_STORE_UNSAFE`).
- **CI base/candidate enforcement (`src/decapod/core/validation_rules.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/core/workspace.rs`, `src/decapod/plugins/policy.rs`, `src/decapod/lib.rs`)**:
  `evaluate_policy_transition_with_approval` resolves the CI base ref strictly from provider metadata (`GITHUB_BASE_REF`, `BUILDKITE_PULL_REQUEST_BASE_BRANCH`) or remote-tracking `origin/HEAD` / unambiguous `origin/{main,master}`, verifies that working-tree `.decapod/config.toml` matches committed `{head}:.decapod/config.toml` when `is_ci` holds, and shares `ApprovalInput::from_environment` across `validation_rules`, `validation_runtime::load_project`, and `workspace::canonical_local_readiness_repository`. `lib.rs::run_govern_command` routes `GovernCommand::Policy` to `policy::run_policy_cli_in_workspace` to handle Cloud `repo.pr-readiness.v1` approvals.
- **Target-map transitions & scoped-proof diagnostics (`src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_history.rs`, `src/decapod/plugins/verify.rs`, `src/decapod/lib.rs`)**:
  `repository_profile::preserve_accepted` enforces `accepted.targets == candidate.targets` (requiring exact transition approval for target additions, removals, or edits) and consolidates platform-key validation around canonical helpers. `validation_history::{FullHistoryLookup, current_target_only_diagnostic}` preserves target-scoped completion evidence isolation and feeds `TARGET_SCOPED_PROOF_REJECTED` diagnostics into `lib.rs::enforce_workbranch_readiness_before_push` and `verify::run_validate_and_hash_detailed`.

## Cloud Wave 2 control-plane, keystore custody, and Cloud workspace runtime (#1836, #1835, #1886)

- **Quota/cap taxonomy, spend inspection & metadata warnings (`src/decapod/core/error.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_todo_operation.rs`, `src/decapod/core/propodus.rs`)**:
  `CloudAuthStatus` adds `QuotaExceeded`, `OverageCapExhausted`, and
  `ProviderDisabled`, mapped cleanly in `cloud_client::diagnostic_for_status_code`
  and `AdapterErrorKind::Quota` in `transport_error_for_repository`, and classified
  under `FailureKind::Authorization` in `cloud_todo_operation`.
  `cloud_client::status_live` sends `AccountOperation::Status`
  (`operation: "resource_limits"`) with DPoP signing when enrolled and projects
  `resource_limits`, `spend_cap_status`, `spend_cap_warning`, and
  `propodus::warnings_from_cloud_metadata(&CloudResponseMetadata)` (`CloudMetadataWarning`).
- **Cross-platform OS keystore, DPoP revoke & device inventory (`src/decapod/core/cloud_dpop.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  `DeviceKeyStore` supports macOS Keychain, Linux Secret Service (`secret-tool`),
  and Windows DPAPI/Credential Manager behind `DeviceKeyStorageBackend::OsKeychain`
  with strict non-symlink mode-`0600` (`PrivateFile0600`) fallback, plus
  non-secret `DeviceKeyInventory` (`inspect`) and `.meta.json` `device_key_id`
  persistence (`record_device_key_id`, `registered_device_key_id`,
  `clear_registered_device_key_id`). `cloud_client::revoke` separates
  `dpc_at_` / `--session-logout` DPoP-signed `action=logout` from management
  Bearer `device_revoke` / `--device-id` / `--all`, reconciles local state, and
  returns `OperationOutcome`; `cloud_client::devices` lists local device custody
  and optional `--live` readiness + header warnings.
- **SQLite-free Cloud workspace custody & validation (`src/decapod/core/cloud_workspace.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/container_runtime.rs`, `src/decapod/core/container_signer.rs`, `src/decapod/core/validate.rs`, `src/decapod/plan_governance.rs`, `src/decapod/lib.rs`)**:
  `cloud_workspace::{admit_cloud_checkout, check_cloud_authoring, custody_bind_or_reconcile, run_with_hosted_todo_store}`
  route Cloud `workspace ensure`, `validate`, and workbranch governance seeding
  through `DactylProofControlTransport` and `CloudCustodyStore` outside the repo.
  For `--container` workflows, `cloud_workspace::{HostCloudRelayHandler, LiveHostCloudRelayExecutor, RelayProofControlTransport}`
  and `container_runtime::verify_running_container_for_invocation` relay only
  bounded custody operations through `HostContainerSignerServer::bind_with_relay`
  while verifying immutable container `Id`, `State.Running`, workspace path, and
  `org.decapod.invocation` labels. `lib.rs`, `validate.rs`, `plan_governance.rs`,
  `trace.rs`, `proof.rs`, `governed_transition.rs`, and `assurance.rs` guard
  SQLite migrations, broker/archive/mandate/watcher checks, and auxiliary trace
  writes when `is_cloud_project` or `DbBroker::is_cloud()` holds. `todo.rs`
  fails unsupported `TodoCommand::Renew` early via `CLOUD_LEASE_RENEW_UNSUPPORTED`.

## Pay-and-use Cloud onboarding, diagnostics, and project routing (#1877, #1896)

- **Error & diagnostic taxonomy (`src/decapod/core/error.rs`, `src/decapod/core/cloud_todo_operation.rs`)**:
  `CloudAuthStatus` adds `RegistrationRequired`, `ProviderLinkStepupRequired`, `PaymentRequired`, `PendingFulfillment`, `AdminApprovalRequired`, and `OrganizationAlreadyEnrolled`. Both `CloudAuthDiagnostic` and `cloud_todo_operation::Diagnostic` add `enrollment_url: Option<Box<str>>` (keeping `DecapodError` under the 128-byte `clippy::result_large_err` ceiling), emit `enrollment_url` conditionally in JSON, and append `; enroll: <url>` in `Display`. `cloud_todo_operation::failure_kind` classifies `PendingFulfillment` as `FailureKind::OnboardingPending` (retryable), `PaymentRequired | AdminApprovalRequired | OrganizationAlreadyEnrolled` as `FailureKind::Authorization`, and `RegistrationRequired | ProviderLinkStepupRequired` as `FailureKind::Authentication`.
- **Pricing URL builder & repository-scoped error mapping (`src/decapod/core/cloud_client.rs`, `src/decapod/core/dactyl.rs`, `src/decapod/core/todo.rs`)**:
  `CLOUD_PRICING_URL` (`https://decapodlabs.ai/pricing`), `is_valid_repo_slug`, and `pricing_enrollment_url` validate `<owner>/<repo>` segments and RFC 3986 encode the query parameter. Shared `diagnostic_for_status_code` backs both `transport_error_for_repository` (delegated from `transport_error`) and `cloud_project::project_auth_diagnostic`, wiring repository slugs through `cloud_client::{acquire, one_time_error, connect, projects, enroll_device_with_connector, request_mfa_step_up}`, `dactyl::CloudConnector::discover`, and `todo::{cloud_todo_diagnostic_with_auth, cloud_error, cloud_adapter_error}`.
- **Account registration & organization-scoped routing (`src/decapod/core/cloud_project.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  `CloudProjectCommand::{Use, Create}` accept `--org` (`organization_id: Option<String>`), checked against `Project.organization_id`, `Creation.organization_id`, and `check_organization`. `identity()` auto-registers `registration_required` accounts via `AccountOperation::Register` (`operation: "account"`). `Response` accepts optional additive fields (`authorization_state`, `pending_fulfillment`, `cloud_org_id`, `admin`, `repo_assigned`, `organizations`, `projects[].organization_id`); `route()` requires `backend_authorized && status == "active" && pending_fulfillment != Some(true)` and invokes `project_auth_diagnostic` / `enrich_diagnostic` on failure.
- **Onboarding & init boundary (`src/decapod/onboarding.rs`, `src/decapod/lib.rs`)**:
  `setup_review_rows`, `customize_setup`, non-interactive Cloud init output, and `onboarding::ready` describe `/pricing` enrollment and automatic resume with no Admin setup wizard while preserving existing CLI contract assertions (`service confirms repository access` and omission of seat/billing pricing copy). `run_init_apply` guards `migration::check_and_migrate_with_backup_report` with `!init_with.backend.is_cloud() && !repo_ctx.effective_backend().is_cloud()` so Cloud refresh never initializes local SQLite.

## Constitution selection, knowledge, and evidence

`core::docs::resolve_scoped_context` selects applicable operation, path, and tag bindings before unique lexical matches. `core::context_capsule` and the RPC resolver use that selection without filling empty advisory results with unrelated text. The existing knowledge and federation owners retain inactive history and project current applicable advisory entries. Corrections commit the new entry and prior-state event in one broker transaction.

`assets/build/compress_constitution.rs` calls the shared source admission check before compression. The check reserves explicit binding and router identities, checks references, and requires review declarations for binding guidance. `assets/tools/constitution_history.rs` produces a reproducible chronology from immutable accepted source and a dated public release capture.

The native boundary adapter (`src/decapod/core/interop/native_boundary.rs`) delegates through literal arguments and ordered single-shot lifecycle composition (`begin_run`, `record_evidence`, `finalize`) to the current pinned kernel while stripping gate-skip environment variables. The flight recorder keeps the merged acceptance observer and adds an opt-in comparison over compact observations. Each operation uses the existing governance, custody, and proof owners.

## Pure report projection does not authenticate proof (#1726)

`core::governed_transition::project_report_publication` reads caller-owned JSON.
Its only production consumer is `core::projection::project_validation_report`;
it has no canonical producer, current task, candidate/base or authority lookup.
A digest and mutually matching caller labels therefore cannot produce PROVEN.
The existing pure helper retains failed/stale/unknown interpretations but leaves
passing reports not_proven and ineligible. The projection exposes an additive
optional `proof_reason` explaining the missing authority and current-validation
remedy. Report identifiers and source remain display data. Actual native
validation, canonical history/workunit proof and consequential publication retain
their existing owners and are not redirected through this projection.

The RPC result also labels all projection inputs as caller-supplied and not
canonically verified. `lib.rs::handle_interop_project` writes those constant
provenance fields after parsing the request; caller-provided origin/verification
labels cannot become authority. Approval formatting preserves the reported
value but does not assert that a policy transition or principal decision ran.

## Reversible integration lifecycle (`core::integration_removal`)

`src/decapod/core/integration_removal.rs` separates repository integration
scaffolding from project-authored instructions and retained governance/datastore
history:

- **Ownership provenance (`integration_ownership.json`):** `decapod init`
  (`lib.rs::run_init_apply` + `record_init_ownership`) and `decapod setup hook`
  (`lib.rs::run_hook_install` + `record_hook_ownership`) record SHA-256 digests,
  file modes, and pre-existing exclusions in
  `.decapod/managed/integration_ownership.json`. Uninitialized or legacy repos
  without that manifest require cryptographic release/fingerprint header proof
  on entrypoints and template/manifest hashes on specs; byte-identical authored
  files without ownership evidence (such as unowned `AGENTS.md` or hooks) are
  classified as `authored` and preserved.
- **Non-mutating inspection:** `Command::Integration` dispatches in `lib.rs::run`
  before session acquisition, migrations, or root-isolation guards, using
  `StorageLock::diagnose` and lock-free `dactyl_db::AccessMode::ReadOnly`
  probes alongside `fs::symlink_metadata` traversal.
- **Crash-safe restoration manifest:** `remove_integration` atomically persists
  `.decapod/integration-restore-manifest.json` (`status: "in_progress"`) with
  exact file bytes and `.gitignore` delta before unlinking any owned file, then
  transitions to `"applied"` and prunes only empty `.decapod/managed/`
  directories. Re-init (`decapod init`) detects absent
  `.decapod/managed/.manifest.json` (with read-only fallback for legacy
  `.decapod/managed/specs/.manifest.json`) and regenerates missing scaffold specs
  without overwriting authored spec prose.

## Cloud control-plane, DPoP custody, Dactyl 0.18.0, and Local/Cloud branding (#1809, #1808, #1769, #1667, #1777, #1778, #1590, #1066, #1158)

- **Registry & Bazel lock alignment**: `Cargo.toml` pins
  `dactyl-db = { version = "=0.18.0", features = ["sqlite", "neon"] }` and
  direct `ring = "0.17"` (locked at `0.17.14`); `Cargo.lock` and
  `MODULE.bazel.lock` lock `dactyl-db 0.18.0` and `quinn-proto 0.11.19`.
  `flake.nix` reads `./Cargo.lock` dynamically.
- **Unified Local/Cloud CLI, capabilities, and store envelopes (`src/decapod/cli.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/propodus.rs`, `src/decapod/core/docs_cli.rs`, `docs/book/`)**:
  `resolve_cloud_env_var_with` prefers canonical `DECAPOD_CLOUD_*` env vars and
  emits once-per-process `CloudEnvDeprecationNotice` for legacy
  `DECAPOD_PROPODUS_API_URL`; `CloudRuntimeConfig::validate_datastore` fails
  closed without the retired Vercel preview default. `CapabilitiesReport` adds
  `backends` (`local`/`cloud`) and the `cloud` subsystem. `propodus.rs`
  recognizes `decapod.cloud.store` (`v1`) envelopes and `Decapod-Cloud-*`
  diagnostic headers alongside legacy compatibility envelopes.
- **Worktree-scoped todo routing (`src/decapod/lib.rs`, `src/decapod/core/todo.rs`)**:
  `Command::Todo` dispatches through `todo::run_todo_cli_in_workspace(&project_store, &workspace_root, todo_cli)`.
  Inline helpers (`add_task`, `get_task`, `list_tasks`, `claim_task_with_lease`,
  `release_task_as_actor`, `get_work_claim`) inspect `cloud_runtime(root)`
  (defaulting absent `config.toml` to local) and route through
  `inline_cloud_todo_factory` when `backend = "cloud"` while preserving
  `*_local` entrypoints for explicit local worktrees. `is_cloud_file_only_command`
  admits observational `workspace status` under `backend = "cloud"` without
  initializing local SQLite.
- **Ed25519 DPoP & host container signer (`src/decapod/core/cloud_dpop.rs`, `src/decapod/core/container_signer.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/dactyl.rs`, `src/decapod/plugins/container.rs`)**:
  `DeviceKeyMaterial` (zeroize-on-drop Ed25519 PKCS#8 via `ring`) and
  `DeviceKeyStore` store device keys outside repository paths (OS Keychain or
  strict mode-0600 `O_NOFOLLOW` file). `DeviceDpopSigner` and
  `ContainerBrokerDpopSigner` implement `dactyl_db::RequestProofSigner` with
  `observe_nonce` tracking and plug into `CloudConnector::with_proof_signer`.
  `HostContainerSignerServer` serves bounded Unix-socket signing for
  `--container` workspaces (`DECAPOD_CONTAINER_SIGNER_SOCKET`), enforcing
  origin, repository, agent ID, operation allowlist, capability separation, and
  immediate revocation while `filter_container_environment` strips raw secrets.
- **Repository access tiers & owner repair (`src/decapod/core/db_maintenance.rs`)**:
  Adds `RepoAccessTier` (`read`/`write`/`owner`), `CloudRepositoryAccessStatus`,
  verbatim `OWNER_REPAIR_V1_SQL`, `execute_cloud_owner_repair_batch`
  (`DactylBridge::atomic`), `fetch_cloud_repository_access_status` (`Read`),
  `evaluate_cloud_repair_authority` (`Write`), `mutate_cloud_repository_tier`
  (`Write`), `execute_cloud_owner_repair`, and local `run_maintain_recover`
  wired into all three `db.recover` CLI/RPC entrypoints.
- **Lease fencing & 5-state proof acceptance (`src/decapod/core/cloud_proof.rs`, `src/decapod/core/dactyl_todo.rs`)**:
  `DactylTodoStore` replaces `RESOURCE_CUSTODY_PROFILE_UNSUPPORTED` with
  exclusive lease claim/renew/release (`claim_task_with_lease_blocking`,
  `renew_task_lease_blocking`) while preserving `#1247` static `atomic_mutation`
  post-condition guards and monotonic nanosecond markers. `cloud_proof.rs` owns
  `ProofLifecycleState`, `proof_capture_fingerprint`, `CloudControlError`
  (`403`/`413`/`429`/`outcome_unknown`), `DactylProofControlTransport` over
  `CloudConnector::control_request`, `custody_bind`/`custody_revoke`,
  `submit_capture`/`submit_verify`/`submit_admit_or_publish`/`submit_retire_historical`,
  `reconcile_operation_after_unknown` (`get_operation`), and
  `reconstruct_attestation`, wired into cloud `todo done --validated`.

## Current workunit validation judgments

`core::validation_history::finish_archive` retains immutable successful
observations and separately withdraws current workunit proof after a completed
task-bound full not-ready judgment. `core::workunit` appends the withdrawal to
its existing canonical journal, checking the observed generation and current
task/custody inside the same database transaction before publishing the cache
projection. The generation advances even when no proof had been promoted, so
an earlier success cannot later authorize that subject. Recovery restores the
journal's narrowed state; it does not reconstruct a success from diagnostics.

Current workunit selection filters canonical history by exact current task
binding before applying the existing proof and currentness checks. It never
falls back to older custody or skips a newer matching stale observation.
General historical lookup preserves its ambiguity contract. Separate stores
remain explicitly unsupported for atomic proof acceptance or withdrawal.

## Workunit declarations retain their proof owner (#1660)

`validation_rules::evaluate_workunit_rule` accepts the opaque, complete current
runtime result before canonical append, with a CLAIMED workunit, supported
full-validation plans, bound living specs and genuine capsule policy lineage.
`workunit::verify_capsule_policy_lineage_for_task` separately requires the
task's context state reference and internally consistent capsule. These
prerequisites stay enforced when recovering from a diagnostic declaration.

`core::workunit::transition_status` obtains current applicability from
`validation_history::current_workunit_proof` and fences accepted append in the
canonical task/proof transaction. File integrity and a declared pass cannot
replace that producer. `tests/consumer_readiness.rs` exercises this through
real CLI task/workspace admission and a current checkpoint using the existing
consumer fixture. It introduces no proof engine or alternate datastore.
Separately initialized workunit stores retain their explicit unsupported
atomic-domain boundary; this regression does not claim convergence.

## Source coverage and execution observations (#871)

The recursive unique-key JSON decoder previously local to
`core::derived_release_profile` now lives in shared internal `core::json`.
Existing release-manifest readers and RPC framing reuse it. Callers retain
their framing budgets and typed schema/diagnostic owners. The extraction adds
no proof authority. Actual-binary controls refuse nested and escaped duplicate
keys on both RPC transports, then recover ordinary negotiation; a separate
Python implementation checks the focused JSON meaning on the same host.

The Bazel interoperability target declares the included Python source as
compile data, matching Cargo's direct include dependency. Required test targets,
commands and budgets are unchanged. The first Bazel run correctly failed to
build when that input was undeclared; no interoperability execution is claimed
for that failed build.

The required broker preparation probe measures the competing mutation's elapsed
time before releasing the mock preparation and awaiting its client cleanup.
It retains the strict ten-second bound and explicitly checks that preparation
was still blocked when the competing mutation completed. Cleanup time cannot
impersonate a measured broker serialization failure; product behavior and the
required native recipe remain unchanged.

The library regression compares every RPC session descriptor with the existing
session bypass predicate and the earlier read-only database inspection route.
Four stale false descriptors are corrected without changing those guards.
The actual-binary manifest scenario checks their emitted values separately.

`lib.rs::parse_rpc_request` propagates malformed flag-parameter JSON through
the existing validation error boundary, just as malformed stdin framing does.
Only absent parameters default to an empty object. Existing specialized
inventory and maintenance diagnostics remain in their own branches. The
black-box regression uses a fresh private Git project, removes ambient gate and
provider overrides, proves rejection before project/session files exist, then
initializes a real project and executes valid ordinary negotiation controls.
It also replays the malformed required extension on that initialized project
before the valid controls, exercising the original false accept and recovery.

`interop::rpc_catalog` emits registered names and manifest metadata from the
same declarations. The public `lib.rs::run` entrypoint builds unknown-name
refusals with `core::rpc::error_response` before resolving project state, opening
sessions or entering specialized schema/database routing. Registered operations
continue through their existing handlers and authority gates. Black-box controls
cover the formerly omitted reconciliation capability and confirm that unknown
names return the typed envelope in a fresh Git fixture without project/session
initialization.

`src/decapod/core/interop.rs` describes implemented operations and known test
locations without executing tests during discovery. Static coverage tables
populate references with `NotRun`; `validate_manifest` refuses execution-state
assertions lacking an authenticated observation surface. Existing full-validation
and canonical workunit producers remain the owners of their own proof domains;
their mere existence cannot prove that a particular conformance test executed.
Adding current observed conformance still requires an explicit binding to those
owners and independently verified test execution, rather than another registry.

## Source-policy currency continuity (#1753)

`entrypoint_integrity::preserves_source_entrypoint_versions` reuses the existing
bounded source-policy reader and requires all four regular entrypoints to match
the committed canonical bodies and version fingerprints. Publication currency
uses generated-manifest release provenance only under that authorization, with
conservative fallback to the base header when provenance is missing/invalid.
Evaluating-release upgrades still refresh Docker and manifest pins. The ordinary
repository rule, required-file checks and sibling integrity gates remain intact.

## UTC timestamp dependency (#1755)

`core/time.rs` owns UTC RFC3339 parsing and established output precision using
`time::OffsetDateTime`. Storage models use explicit string serde; Dactyl retains
nine-digit transaction markers and accepts legacy SQL UTC timestamps. Cloud
session and policy expiry still fail closed on invalid input. Epoch-Z command
envelopes retain their separate existing representation. Cargo and Bazel resolve
the same maintained dependency, without disabling dependency-policy checks.

An explicitly configured internal Decapod-development policy can tolerate
entrypoint release/package version drift only for the exact canonical Decapod
repository identity and verified source lineage. It still reconstructs each
immutable commit's source template and validates its release-bound fingerprint.
Consumer repositories retain strict alignment. This policy does not waive
execution, custody, source, target or publication evidence and is omitted from
normal generated configuration and agent discovery.

## Publication proof continuity (#1747, #1748)

`core::validation_history::PublicationReadiness` owns the runtime's opaque
completed evidence, original task binding and external evidence directory. It
is constructed from the live result, never from an agent-supplied receipt.
Publication reuses `CurrentEvidenceInputs` to measure source/history, policy and
native tool inputs, and rechecks the existing task/workunit/epoch binding.
`workspace_publication` compares remote repository, branch, head and base to
that same proof before creation and during final readback. Its final callback
owns the failure/quarantine boundary, preventing a later unchecked error path
from returning admission. The existing provider and native proof engines remain
the authority; no additional proof store or reusable admission token is added.

## Agent-facing escalation convergence (#1690–#1692)

`core/mentor/reflection/escalation.rs` composes source observations with the
existing `reflection` continuation, `plan_governance` journal and
`plugins::policy` authority owner. It adds no tables or reasoning runtime.
Typed proposals bind canonical intent and the missing subject; receipts retain
digests, source identities, typed reasons, progress and dispositions. Prose and
literal source bodies remain transient. The existing lock, custody checks,
freshness checks, idempotent submissions, 64 KiB journal limit and three-round
budget remain authoritative. Literal byte predicates do not establish semantic
relevance, source authenticity, actual test execution or publication readiness.
`governed_transition::CapabilityGap` distinguishes agent-directed inference
escalation from a separately admitted human dependency. Cooperating harnesses
invoke the protocol; arbitrary external conversation cannot be intercepted.

## Core and CLI selection dependency closure (#1672)

`assets/tools/source_ci_profile.rs::{core_test_inputs,cli_test_inputs}` composes
the existing source selectors with their recipe test inputs. Shared consumer
fixtures and Bazel target declarations select both existing lanes; named runtime
fixtures select the full core recipe. CLI aggregate inputs select the unchanged
three-target recipe. `selected`, `commands` and `inventory` remain the existing
authority surfaces, covered together by
`required_test_source_changes_retain_the_complete_owning_recipe`. This changes
selection, not check IDs, execution commands, release-only disposition or the
accepted controller's authority. Shard activation and performance evidence remain
separate obligations under #1672.

## Checkout custody and non-Git diagnostics (#1661)

`core::authoring` enforces one live checkout per task lease transactionally with
the existing task journal and workspace lifecycle events. Renew advances the
binding generation; yield, release, reclaim, handoff, terminal status and prune
retire it. `core::fleet_coord` treats `resource:<name>` as a resource reservation,
not a repository path. Release and publication consume the corresponding gate.

`workspace::get_workspace_status` remains fail closed for non-worktrees and
unavailable custody evidence. `lib::run_validate_command_local` permits non-Git
projects to execute only explicitly partial diagnostic scopes without workspace
admission. A successful project check has no publication judgment. Full validation
still requires a registered, governed candidate. Host custody remains cooperative
and is not an OS sandbox against direct filesystem or Git access.

## Composed reflection continuation

`core/mentor/reflection.rs` composes the existing mentor ADR detector, canonical
plan constraints, execution-custody capture and governance-document lock/atomic
writer. Orientation and `mentor.obligations` share this implementation. One
optional journal in `GovernedPlan` preserves at most three compact receipts and
a terminal stop; it adds no database table, index, event stream or transcript.
Current plan/accepted-base, policy, ADR and supplied source identities invalidate
dependent conclusions. The existing plan execution, trajectory checkpoint/resume
and validation boundaries reject binding unresolved or stale reflection.
The unchanged approval and exact-candidate publication gates remain necessary.
The reflection contract hash reuses the plan's existing acceptance/progress
reset on a clone. Approval and measured phase/gate progress do not consume
reflection rounds; changes to the actual phase/gate definitions still invalidate
convergence. The original execution and proof gates remain authoritative.
Mentor text matches stay advisory. `state::project_federation_decision` now
honors lifecycle before labels and preserves confidence, scope and provenance;
an inferred/imported accepted tag cannot become a human-confirmed decision.
ADR context identity and potential-conflict detection consume the same bounded
captured bytes, followed by current-source revalidation before the atomic write.
Case-folded proposed paths and challenge identities prevent spelling-only
aliases from being counted as progress on case-insensitive workspaces.

## Registry dependency closure (#1638)

`Cargo.toml` pins Dactyl 0.16.1 while retaining `sqlite` and `neon`, and the
existing default `supabase-cloud` feature still forwards `dactyl-db/supabase`.
Cargo resolves the registry checksum and patched Quinn protocol floor; pinned
Bazel regenerates its crate-universe metadata from those same committed Cargo
inputs. Nix consumes `Cargo.lock` directly and needs no Git output hash or
separate package pin. The SDK requires Rust 1.85, below the existing Decapod
1.96.1 toolchain. HTTP/3 stays disabled. No cloud/session/authorization code
is changed by this dependency alignment.

## Managed cloud connector and crash-safe custody (#1628)

The agent-facing handoff carries a validated `authorization_url` separately from
recovery text. `core::cloud_client::pending` directs the caller to poll
`decapod cloud login` at two-second intervals for at most five minutes and then
resume its original task. Individual invocations stay bounded and daemonless.
`cloud login --restart` is the explicit agent recovery entrypoint for uncertain
one-time state; it never repeats the interrupted exchange. `core::todo` retains
the original add operation ID and browser URL when connection preflight fails.

`core::cloud_client::connect` composes the public Dactyl `CloudConnector` with
the private `core::cloud_session::SessionStore`. Dactyl resolves discovery and
the physical route; the active init/session/TODO path does not use the legacy
Propodus HTTP client or ambient provider/token selectors. Decapod supplies the
Git-origin repository target and an opaque bearer to the managed bridge.

The session binding contains the validated origin, repository, and canonical
main-checkout identity. Linked worktrees share a binding; distinct clones and
origins do not. Private Unix files, no-follow opened descriptors, ownership and
link checks, bounded records, a stable exclusive lock, and synchronized atomic
replacement protect durable custody. Credentials and pending bootstrap state
are never stored in the project. Every persisted phase validates its required
session/bootstrap/code shape before orchestration uses it.

Preparing, code exchange, session exchange, and refresh persist an in-flight
marker before dispatch. Reopening an interrupted one-time phase yields
`RestartRequired`; no uncertain mutation is replayed. Status polling and
same-session account completion resume safely. Received codes and rotations
are durable before later requests. Explicit bearer rejection invalidates that
same bearer under the refresh lock without discarding a newer concurrent
rotation. Denied or unresolved entitlement retains a safely retryable account
completion. `DactylTodoStore::check_read_access` uses an existing read-only,
service-authorized task query; health checks never stand in for authorization.

Unsupported cloud repository-datastore commands fail before local migration,
presence, group-broker, or SQLite startup. Explicit file-only controls retain
their own path; this is a capability boundary, not remote kernel parity.
`tests/cloud_managed_session.rs` exercises the binary through local fixtures;
it cannot establish server RLS, PostgreSQL atomicity, or protected hosted policy.

## Agent-invoked authority across local and cloud repositories

The repository's agent remains Decapod's operational caller. Solo/local work
uses its existing cooperative session and workspace custody; no external
account is required. In cloud mode, Decapod carries a managed session bearer
to Propodus through Dactyl's opaque storage context. Propodus independently
resolves the authenticated GitHub-linked principal, live membership,
repository grant and entitlement. A client-provided agent ID or local RBAC
role label can identify the executing agent but cannot elevate cloud authority.

The coordinating backend maintains `read`, `write`, `maintainer`, and
`owner` tiers; a contractor is a user with a bounded repository-scoped
grant, rather than a special class of agent. Cloud task custody couples an
agent label with its authenticated principal, so the same label supplied
under a different principal cannot release or complete the claim. Reviewed
cross-principal repair remains a separate privileged operation. These
backend guarantees are developed and proved in the companion Propodus
migration; this repository's client fixtures prove only request routing and
denial propagation, not remote PostgreSQL authorization or Git merge rights.

## Storage-independent version dispatch

`src/decapod/lib.rs::run` dispatches `system version` alongside the bootstrap
commands before project discovery, session acquisition and migration. Binary
version metadata has no project-store dependency. Normal project commands still
initialize storage and report a detected migration once; version reporting
neither consumes that notice nor repairs unsafe datastore permissions.

## Bounded macOS epoch enumeration

`core::validation_epoch::input::mac_directory` enumerates a pinned directory
through `fdopendir`, using a new `openat` description for an independent cursor.
Entry classification uses `fstatat` with `AT_SYMLINK_NOFOLLOW` relative to that
same stream. Owned names and type flags feed the existing repository-signal
walker; file selection, hashes, entry/depth/byte/time bounds and safe reads remain
owned by their existing functions. macOS never reopens an observed pathname or
uses `/dev/fd` for enumeration. Linux retains its `/proc/self/fd` reader. This
internal iterator adjustment adds no public command, authorization or datastore
contract. Regression coverage replaces an enumerated path with a hostile symlink
and drops the original handle while verifying the stream remains pinned.

## Governed transition judgment

`src/decapod/core/governed_transition.rs` is the kernel that decides whether an
attempted change is admissible and whether a completion or publication claim is
proven. It does not choose the next unit of work. Canonical head, rules
fingerprint, and verifier come from `state::canonical_snapshot`, which is the
same revision and provenance resolver used by `state.resolve`. The judgment
does not keep a second definition of that identity.

`plan_governance::instruction_readiness` evaluates recorded instructions from
the current governance plan. Orientation projects those same blockers and
remediation, and approval, execution checkpoints, validation, and publication
enforce them. Its source revision binds the recorded inputs independently of
approval or phase progress. The existing validation epoch binds proof to the
applicable plan after a correction.

For selected work, plan approval also binds the accepted policy's semantic
revision. The shared readiness gate compares that revision before progress or
publication. Refreshing a target with unchanged selected-work policy preserves
plan approval. Reapproval after policy changes resets old phase progress.

A task verification row is an index. `judge_stored_verification` re-hashes the
bound files and checks that the proof digest matches that reconstruction under
the canonical snapshot. A pass status or a digest written only into SQLite is
not `proven`. Material decisions are appended to the existing `traces` event
stream and rendered by the flight recorder.

Canonical order is Git identity, then task revision, lease, and claim scope in
the datastore, then evidence bound to that identity. Projections such as
`project_validation_report` derive a judgment from those records. Task comments,
verification notes, `passes: true`, and an agent-written `publication_ready`
boolean are not authority.

`effective_verification_status` returns `unproven` when a passing status is
bound to a task revision but `proof_plan_results` has no output digest.
`work_claim::from_todo` then stays blocked. `state_commit::verify` rejects an
empty scope record or a missing expected root. `state_commit::freshness`
reports `stale` when the committed head, rules fingerprint, or verifier differs
from the current identity, and `unknown` when either identity is incomplete.

Validation rules no longer drop an Error or Critical rule because a forbidden
path changed. `evaluate_workunit_rule` does not pass because a manifest key
exists. Project and task overlays cannot replace a `NonOverridable` rule body.
The publication-phase rule `decapod.publication.fresh_proof` runs only when the
caller sets `include_publication`.

Verifier integrity, runtime capability attestation, and blocker classification
live in the same kernel. Each isolation axis on `VerifierEnvelope` is an
`IsolationAttestation` with its own observation, source, and evidence
reference. A reference on one axis cannot establish another. A native-trace or
external-observation label without a usable reference stays `unknown`.
Integrity also compares `canonical_input_hash` with the completion evidence
`inputs_hash`. `CapabilityAttestation` keeps observed support only when a
native or external evidence reference is usable and the `StateIdentity` is
current. It is not `capabilities::CapabilityRegistry`. `classify_blocker` uses
`AdmissionCause` and optional `ProofCause`. It ignores reason prose.
`transition_trace` adds `blocker_class` and `required_capability` only when a
class is known. `capability_gap` is a pure record: runtime for context, state,
tool semantics, coordination, policy, verification, and mechanical work, and
frontier only for inference. No second state machine, harness adapter, or
capability router was added.

## Claim scope command coverage

The `claim_boundaries` module in `tests/cli_contracts.rs` runs distinct CLI
processes from a main checkout and a separate Git worktree. A barrier starts
two disjoint explicit-file claims together, then read commands from both
worktrees verify canonical-store identity and persisted assignment. The test
also submits an overlapping claim and verifies that rejection leaves it
unassigned. No database state is injected to construct either scenario.

## Historical proof replay identity

`core::validation_history` preserves successful full-readiness evidence in the
existing local canonical verification event stream, indexed by the validated commit.
It adds no parallel datastore or background service. `lib.rs` captures the
task binding before proof starts and rechecks it at the durable append boundary.
Native, repository-local and provider execution share that boundary; partial
CI checks, snapshot preparation and failed proof cannot create successful
history. An append failure revokes the returned publication readiness.
Cloud-backed validation keeps its existing authority path; this local history
implementation does not claim cloud task completion support.

The archived record retains the complete bounded check plan, execution results,
material identity and optional decision assessment. It survives deletion of the
temporary execution directory without promising permanent raw build logs.
Full proof remains outside `.decapod/governance.json` and the frozen candidate,
so recording it does not change the commit it proves. The tracked validation
section retains its existing prerequisite-only meaning.

`plugins::verify` uses a distinct historical completion proof. It checks the
original task contract, owner and lease lineage against the canonical task
journal, then verifies integration into the accepted branch. The validated
candidate, its original accepted base and the observed integration are separate
identities. Task completion and proof repair use the existing atomic revision,
dependency, verification and journal transaction. A completed but unverified
task retains its original completion timestamp and revision when repaired.

Historical replay does not run current-workspace validation or bind unrelated
later work to the old task. It cannot satisfy the full current-candidate gate
used by `workspace publish`. Missing, corrupt, ambiguous or mismatched evidence
fails closed rather than selecting a convenient successful run.

`workspace_publication` derives omitted GitHub PR metadata only on the creation
path. It reads non-merge commits between the verified remote base and head, and
then rechecks admission immediately before creation. Existing matching PRs
continue through readback without changing their metadata.

## Candidate and accepted-target custody

Source-CI validation binds execution evidence to the immutable candidate and
accepted target revisions. When master advances, the worktree must incorporate
that accepted revision and generate fresh candidate-bound evidence; a push proof
that names an older base is a custody failure even when the Rust tests passed.
The #1524 validation failures were this target mismatch, not evidence of a test
failure. Release projection refreshes remain required when the installed
Decapod version changes.
The validation trajectory remains bound to the original claimed PR task while
supporting reconciliation work is attached to the same governed plan; auxiliary
work items must not replace the identity used to authorize publication.
The v0.126.2 master update changed only the Decapod package version in the
reviewed `Cargo.toml`/`Cargo.lock` inventory. The workflow, action and adapter
contracts were unchanged, so the required-profile source digest is updated to
the complete current inventory reported by `decapod init --proof --dry-run`.

## Consumer inventory test boundary

`tests/support/justfile_inventory.rs` copies the Rust fixture under
`tests/fixtures/justfile_consumer/` into an isolated Git repository and runs the
actual initialization CLI. It compares the inventory's `Justfile` digest with
exact index bytes. The macOS test checks APFS and inode aliasing before exercising
the same path, failing instead of skipping incompatible filesystems. Fixture
module tests are compiled into `cli_contracts`, avoiding nested builds.
`source_ci_profile::commands` runs that module in the existing required macOS
job as well as the Linux CLI target; normal custody and candidate binding apply.

## Broker caller custody

The finite group broker in `src/decapod/core/group_broker.rs` serializes local
mutations without adopting the elected leader's identity. Protocol version 3
requires an explicit caller context: canonical working directory and a closed
allowlist of agent, session, task, correlation, idempotency and claim-autorun
fields. Each child command clears those inherited fields before installing the
request values; absent caller metadata cannot fall back to the leader's values.
The ordinary session and operation-policy checks still run in that child.
Context conveys the caller's execution inputs, not a grant of trust or approval.

The local `todo archive` and `todo done` commands identify typed refusals from
their pre-write policy and delegated-grant gates before entering the task
transaction. Specifically, `todo.done` (`TodoCommand::Done` and
`complete_task_for_actor` in `src/decapod/core/todo.rs`) maps pre-write
`enforce_task_operation_if_delegated` denials (`GRANT_CUSTODY_NOT_HELD`,
`GRANT_LEASE_UNSPECIFIED`, `GRANT_LEASE_EXPIRED`, and other grant denials) and
pre-transaction `PolicyDenied` refusals to `MutationRejectedBeforeWrite` with
supported completion-path recovery guidance, and
`exclusive_lease_completion_gate_on_conn` consults
`effective_grant::task_requires_delegated_grant_on_conn` so scoped or delegated
tasks do not advise yielding the lease for plain completion. The broker's own
child conveys `MutationRejectedBeforeWrite` through the reserved
`PRE_MUTATION_POLICY_DENIAL_EXIT` status (`src/main.rs`). The parent records the
denial using the existing durable `NOT_COMMITTED` dedupe envelope
(`BROKER_POLICY_DENIED`, no commit marker, no retry delay) rather than
`BROKER_UNKNOWN`. Other failing child exits continue to leave the requested
mutation's outcome uncertain.

The active session password is transported only on the existing restricted local
socket, without a debug representation, response echo or durable request storage.
Dedupe stores only the result and a structured digest of arguments and non-secret
caller context. That digest binds identity and worktree while permitting password
rotation for an already authenticated same-caller retry. Unknown context fields
and inconsistent payload hashes fail closed; old context-free broker clients
cannot silently execute under a leader's identity. Caller isolation remains process-based. Election and storage ownership have finite
foreground lifetimes; this adds no daemon or service.

`tests/group_broker.rs` exercises two callers claiming distinct tasks through a
third caller's live broker and checks returned and persisted ownership; the
unit suite covers actor/workspace replay separation, credential rotation,
rejected context keys and removal of absent leader metadata. These are required
regressions, not a claim that unexecuted candidate tests have passed.

## Native completion custody

`validation_runtime::write_native_completion` writes and syncs native receipt
and verdict into a private temporary directory outside the frozen checkout and
Git metadata, then publishes the pair with one directory rename. No fallible
operation follows that publication point. Creation, partial-write or sync
failure leaves no published successful pair and the returned report fails closed.
`workspace::ensure_required_governance_artifacts_in_pr` checks required intent
and trajectory material independently of legacy preparation receipts; the full
readiness boundary remains responsible for all selected proof and final custody.

## Architecture Overview

Decapod is a Rust governance kernel invoked by coding agents through a CLI and
structured RPC. It connects human intent, project authority, coordinated
execution, and evidence in repository-owned state. Each invocation is finite;
the repository carries the work between invocations.

Source adoption inventory in `src/decapod/core/init_reconciliation/mod.rs` binds
actual directory-entry paths, rather than successful filesystem probe spellings.
The `source_entry_path` resolver checks source components and the existing
reviewed symlink policy first, then resolves each existing discovery root to its
exact entry spelling before `Discovery::visit` hashes it. This keeps a single
`Justfile` from producing a phantom `justfile` on case-insensitive filesystems;
distinct entries on case-sensitive filesystems remain separate even when their
contents or underlying inode are identical. Discovery still includes untracked
files and works before Git initialization, so a Git-only listing cannot hide new
build inputs. Snapshot binding remains exact and does not forgive case-only
working-tree drift from the tracked candidate.

Spelling resolution reads at most 8,192 entries per containing directory and
rejects ambiguous or unresolved aliases, while the existing source entry,
depth, per-file and total-byte bounds remain in force. Failure returns an
incomplete-discovery blocker rather than a partial accepted inventory. Tests in
`init_reconciliation/tests.rs` cover both Justfile spellings without Git,
same-content and hardlinked distinct names, nested spelling resolution and the
lookup bound; their filesystem-sensitive branches exercise the host's actual
case behavior and do not claim emulated APFS or Windows execution on Linux.

`snapshot_provider::public_buildkite::CurlPublicReader` retains its typed,
anonymous GET authorization and bounded redirect loop. Artifact redirects admit
the exact documented `https://buildkiteartifacts.com/` origin and legacy owned
S3 bucket, then apply the same four-UUID layout, producer-job and safe object-path
checks before following. Provider metadata and content hashes still bind the
download. No arbitrary host, authentication, alternate downloader or new backend
is introduced. This controller prerequisite keeps the accepted active evidence
policy; the separate stricter rollout waits for independent controller release.

Functional qualification and product permission remain distinct. Following the
maintainer's delegated decision, the native reducer allows valid conservative
abstention on a ready control while retaining the original expected-accept
mismatch. Both actual backends must demonstrate genuine ready-work approval and
every adverse/protocol control must pass. Raw response and numerical verification
remain mandatory. The shared live predicate continues denying abstaining work;
qualification cannot convert uncertainty into publication permission or claim
all oracle labels matched.

## Direction

The d3ebad07 eight-run recipe actually compiled and passed40native tests and
real Metal probe/32recurrence comparisons. Pinned download failures56/28
prevented all three numerical model comparisons and most evaluation phases.
The last CPU shard executed22cases, with4false-ready proxy outcomes,
11abstentions and1unsupported-length case; this is incomplete evaluation.
The final aggregate remains strict, but now retains independently collected
phase diagnostics even if an earlier missing numeric export stops scientific
verification. An error report is not acceptance or new model-equivalence proof.

The product is a local-first command-line runtime with a structured process RPC
surface. Agents invoke it at decision and state-transition boundaries. Durable
repository records provide continuity instead of a resident orchestration service.

## Current Facts

- Rust implements the `decapod` binary and its supporting library
- The binary embeds Constitution data and agent documentation
- Local runtime state uses Dactyl-backed SQLite; cloud routing is optional. The
  SQLite shared library is loaded dynamically from the host, and the Nix flake
  package carries it in its runtime closure (`packages.sqlite-runtime`, wired into
  `packages.default` via `LD_LIBRARY_PATH`) so `nix run` needs no host libsqlite3 (#1536)
- `packages.default` is reproducible on `x86_64-linux`: two builds from the same
  locked inputs are byte-identical (`nix build --rebuild`). On `aarch64-darwin`,
  upstream Nix rebuilds can still differ in the Mach-O `LC_UUID` and its one
  code-signature page hash; Lix rebuilds are byte-identical. The Nix flake
  workflow checks the `x86_64-linux` rebuild on each release merge. The
  constitution build script
  (`assets/build/compress_constitution.rs`) serializes only `BTreeMap`s, so the
  embedded JSON keeps one key order, and the flake maps the build directory to
  `/build`, because on Darwin it is random and rustc embeds it (#1176)
- The Nix flake workflow has credential-free release identification and build
  proof, followed by a separate native GitHub Actions-only Cachix publisher.
  The publisher executes native locked builds, smoke checks and Linux rebuild
  proof again before sending `packages.default` for `x86_64-linux` and
  `aarch64-darwin` to `decapod`. It requires a valid `CACHIX_AUTH_TOKEN` and
  fails closed if missing; Buildkite import, manual runs, ordinary merges and
  pull requests cannot publish (#1177). The reviewed workflow hash in the
  compiled readiness profile and the source-inventory digest must both match
  this reviewed source definition.
- Git worktrees and supported containers provide task execution isolation
- CLI and Decapod-specific process RPC are the current integration surfaces

## Topology

The runtime is organized by responsibility:

```text
Agent or harness process
  decapod CLI / structured RPC invocation
    Authority and context
    Task custody and workspace lifecycle
    Governance records and proof gates
    Storage facade and bounded provider adapters
Repository
  Source and Git history
  Authored specifications and tracked governance
  Runtime datastore and managed evidence
```

## Component Responsibility Matrix

`src/main.rs` enters the library runtime. `src/decapod/cli.rs` defines command
surfaces; `src/decapod/lib.rs` dispatches them. The core implements governance,
state, task custody, workspaces, context, and proof. Plugin modules provide
capabilities such as knowledge, federation, policy, health, and bounded
automation. Embedded Constitution data and agent documentation ship with the
binary.

The agent interprets the request, plans and performs work, configures the
project's build, test and CI paths as needed, writes living specifications, and
gathers evidence. Decapod steers those responsibilities through project rules,
state and actionable reports, evaluates supported transitions, and persists
their state. Validation is one phase in that lifecycle. The runtime does not
own a model loop or keep a background service running for a task.

## Native command sequences

`core::native_proof::Invocation` retains the existing reviewed direct command
and may carry up to 63 ordered `InvocationStep` successors. This extends the
same bounded runner rather than introducing a workflow interpreter. All commands
share one owned scratch directory, the original check deadline and cumulative
output allowance. Each executable joins the measured toolchain closure; the
invocation digest binds the complete ordered argument, directory and environment
declarations. Failed or unexecuted successors cannot satisfy the parent check.
The source adapter uses this for finite Cargo recipes when their existing
platform and toolchain prerequisites are met. mdbook still needs its independent
version-resolution adapter. Shell, Docker, generated executable,
foreign-platform and derivative adapters remain explicit obligations; sequence
support alone does not establish complete native/Buildkite equivalence.

`assets/tools/build_lifecycle.rs` supervises Bazel (`--run_under=//:build_lifecycle`)
and Cargo build/test invocations inside an atomically allocated per-invocation
scratch directory. After child exit and bounded process-group teardown,
`Scratch::clean` verifies parent and scratch directory identity before removing
the owned scratch tree. On Unix `PermissionDenied` (including mode-`0o000`
rootless container overlay directories left under a disposable `HOME`),
`Scratch::recover_owned_permissions` restores owner `0o700` traversal only on
verified same-UID, same-device non-symlink directories within bounded depth and
entry limits, leaving `cleanup_diagnostics` read-only and external caches or
symlink targets untouched.

## Execution Path

An invocation parses a command or RPC request and resolves its project context.
The applicable session, authority, claim, workspace, and policy checks run before
the governed operation. Stateful paths reconcile supported migrations and use
the canonical storage boundary. The operation records its required evidence and
returns a scoped result or actionable blocker. Read-only discovery remains
available for diagnosing missing or damaged state.

## Intent, authority, and context

The human request and clarifications establish meaning. The agent records its
accepted interpretation, scope, assumptions, and proof expectations in governed
project artifacts. This context remains valid when execution moves into an
isolated workspace.

The Constitution provides structured engineering guidance. `core/DECAPOD`
routes broad intent toward the smallest relevant doctrine surface. Project
configuration and recognized directive bodies in `.decapod/OVERRIDE.md`
specialize that authority. Resolution records the applied directive, source,
hashes, byte count, and precedence; a malformed or conflicting overlay fails
visibly.

Orientation and context capsules bind selected sources and policy to the
task. Capsules use canonical serialization and hashes so consumers can verify
their recorded inputs. A hash establishes content identity, not the truth or
completeness of the selected context. Repository mapping respects tracked and
non-ignored inputs rather than traversing dependency and build trees without
bounds.

## Concurrency and Runtime Model

Sessions identify local agent custody. Todos and their claims coordinate
assignments, leases, dependencies, and handoff. Exclusive claims reject active
ownership conflicts; supported shared ownership remains explicit.

Workspace creation requires the applicable claim and builds an isolated Git
worktree or supported container-backed workspace from an accepted committed
base. The root checkout's unrelated staged, tracked, untracked, and ignored
changes remain in place. Branch names and directory names alone never establish
ownership.

The canonical governance root resolves shared runtime coordination for managed
worktrees. Authored specs, generated workspace projections, and the active
tracked governance document belong to the work branch. This separates shared
coordination from the candidate files being reviewed.

Container and workspace lifecycle receipts bind the invocation, path, directory
identity, and creating runtime where applicable. Bounded subprocess helpers
capture output and terminate and reap owned children on failure. Cleanup acts
only on established ownership and preserves uncertain resources with a recovery
diagnostic.

`plugins/container.rs::finalize_container_branch` separates child success,
publication, foldback and disposal. Failed commands may return their branch for
recovery but never invoke push or PR publication. Successful PR requests call
`workspace::publish_workspace` on the owned clone, using the same governance,
exact-candidate validation, normal push and verified draft-PR path as the public
workspace command. Publication may create a checkpointed commit; foldback occurs
afterward so the host receives the final candidate. Push-only execution returns
the branch first. A local-only/publication option conflict fails before runtime
startup, and an inconsistent explicit/configured publication base fails with
retained-workspace recovery instructions.

Foldback uses Git's ordinary non-forcing ref update, including its atomic rejection
of non-fast-forward host divergence. A checked-out host branch uses the existing
fast-forward-only path. Neither recovery nor success authorizes overwriting
independently advanced host history.

`cleanup_workspace_clone` separates runtime removal from workspace disposal.
Failed or interrupted commands keep the clone even if foldback succeeded.
Successful disposal requires foldback, the expected attached branch, an ordinary
visible index, no added or changed refs outside the returned branch, and the
bounded shared `workspace::worktree_is_dirty` check. `prepare_workspace_clone`
captures inherited refs after initialization; comparing raw ref OIDs preserves
new stash, side-branch and annotated-tag custody without treating unchanged
inherited refs as new work. Index inspection is NUL-delimited and never clears
assume-unchanged or skip-worktree flags. Unknown Git state fails closed with the
retained path; ownership is rechecked before removal. These are cooperative,
post-execution checks, not an atomic filesystem snapshot or reflog preservation.

## Deployment Topology

The installed product is an on-demand executable on the host or in a managed
execution container. Its managed Dockerfile supplies the agent's execution
environment; an application's own Dockerfile remains a separate product artifact.
Git, the selected container runtime, optional hosted storage, and optional remote
providers have independent availability and access requirements. Selecting an
adapter does not establish that its external service was provisioned or verified.

## Data and Contracts

Decapod separates several kinds of state:

- `.decapod/config.toml` records project configuration
- `.decapod/OVERRIDE.md` records human-editable project authority
- `.decapod/managed/specs/` holds the agent-authored product contract plus
  explicitly marked generated projections
- `.decapod/governance.json` is the single tracked governance document for
  the accepted baseline and active change, including claims, checkpoints,
  plan, trajectory, validation, and optional observations
- `.decapod/data/decapod.db` is the canonical local runtime datastore for
  coordination and event evidence
- Ignored workunits, context capsules, and managed artifacts hold current
  execution state and evidence whose custody is governed by their contracts
- Git preserves accepted source, specifications, and governance history

A fresh work branch receives a fresh active-change journal while carrying
accepted policy and unresolved obligations forward. Ordinary repeated calls,
renames, and rebases preserve the active workstream. An accepted merge and a
published release are separate facts.

Starting another trajectory run is a guarded journal transition. Under the same
governance-document lock, `trajectory::init_trajectory` proves that the complete
predecessor document is recoverable from Git before replacing trajectory and
intent custody. Historical Jev observations remain read-only and preserved. An uncommitted failed or interrupted run
cannot be discarded by choosing another run ID; the agent continues that run
or checkpoints and commits it before starting another. Git remains the history
store rather than a second snapshot database.

`governance_document::checkpoint` checks unstaged material and ID reuse inside
the existing document lock, before and after loading current authority and
measuring material respectively. This prevents a cooperating writer from
classifying another checkpoint’s temporary publication file as authored input. It preserves the
first record, rejects conflicting content before saving, and treats an identical
request as a no-op. Proof references are sorted and deduplicated before comparison.
The material digest includes staged source and governed semantic inputs, but
excludes the checkpoint list itself. Cooperating document writers serialize;
this does not claim isolation from an unrelated process mutating the Git index.

Governance document writers lock the complete read-modify-write operation and
write atomically. Related sections share intent and epoch references instead
of creating competing copies. Generated views remain projections of their
inputs and never become a second authority.

Plan acceptance is bound to its execution contract through the existing locked
mutation boundary in `src/decapod/plan_governance.rs`. Material plan, phase, or
gate definition edits return the plan to `DRAFT` and clear every phase/gate
progress flag and timestamp. Exact no-op updates preserve progress. The
conservative all-phase reset prevents later phases from retaining evidence that
depended on an earlier contract. Reapproval is a separate declared transition;
phase entry/completion cannot manufacture approval from draft state.
`validate_plan_progress` is shared by explicit transitions, execution checks,
and the publication validation gate to reject inconsistent completed state.
This adds no separate storage, authority service, or harness-specific runtime.

## Persistence boundary

Decapod owns domain schemas, transition rules, migration order, identity,
retry policy, and the meaning of events. All application storage access crosses
the Dactyl facade in `core::dactyl_db`. Dactyl owns physical execution, access
mode, atomicity, normalized results, and its supported integrity and recovery
operations.

Local physical connections hold shared advisory lifecycle guards, preventing
file replacement while SQLite owns transaction locking. Maintenance takes an
exclusive guard on the same canonical, stable sidecar inode. Same-thread
maintenance connections can nest; unrelated threads cannot inherit exclusive
access, and shared-to-exclusive upgrades fail until handles close. No persistent
lock filename is a stale lease to delete.

Material task and agent-state mutations commit with required event evidence.
Task revisions and conditional updates reject stale transitions. Canonical
events use named streams with unique event identity and per-stream sequence.
Consumers use the semantic event interface; legacy JSONL and split stores are
migration inputs rather than live alternate stores.

Event-table initialization reads one Dactyl schema snapshot inside its migration
transaction to locate legacy streams, their columns, and the canonical event
sequence indexes. Import preserves the journal interlock and restricts index
replacement to the event table.

Optional cloud routing is repository-scoped. Decapod derives repository identity
from the supported Git origin and accepts an authenticated opaque datastore
route. The hosted service owns its authentication and tenancy boundary; Dactyl
owns transport and physical execution. A local transaction test does not prove
that a deployed service implements the same contract.

Task proof keeps its subject in the existing verification-artifact JSON: the
stable `task_id` and the exact `task_revision` accepted by the completion
transaction. `PreparedTodoVerification::persist_on_connection` binds the final
revision after `done`; explicit recapture binds the current completed revision.
`todo::effective_verification_status` is the shared eligibility boundary for
work claims, dependency admission, exclusive completion, aggregate verification,
and read-only diagnostics. Historical proof remains visible when its binding is
missing or stale, but cannot authorize current work.

Verification and batch recovery carry the task and baseline they actually
inspected. Under one broker transaction they compare status, revision, proof-plan
bytes, artifact bytes, and the previous verification outcome before recording
new results and canonical events. Batch refresh returns its exact written
snapshots rather than selecting newly appeared tasks into an earlier validation.
Recovery keeps every refreshed row pending while aggregate validation runs with
exactly those task-proof admissions scoped to the recovery. The final transaction
checks each admission against current task, epoch, output, and file evidence,
then promotes the complete batch atomically; an error cannot leave partial passes.
The exemption affects only selected proof admission; completed-task counting
still enforces the required governed plan. A scope guard restores temporary
verification exemptions on every return, including recapture and completion's
nested validator calls.
Prune deletes proof, reopens the task, increments revision, and records its event
atomically. The legacy replay helper lacks complete revision history and removes
revision authority from its projection while retaining the original events.
This uses existing task revisions and SQLite/Dactyl transactions, not another
state store or execution runtime.

## Runtime reconstruction and execution continuity

`core::todo::task_journal` extends the existing canonical TODO event stream with
versioned projection checkpoints. Task scalars, revision, lease generation,
ownership, dependencies, and proof bytes are captured by the task transaction;
legacy event logs are not assumed to contain those complete preimages. An
explicit baseline records existing authority without inventing earlier custody.
Chain validation checks identity, predecessor and projection digests before
restoring a projection. Divergent live authority is not overwritten.
A surviving mutation beyond the last checkpoint blocks reconstruction. Complete
journal-tail removal cannot be detected without independent evidence; this is
not an externally sealed tamper-proof log. Post-baseline legacy imports and
sequence renumbering require an explicit migration instead of silent repair.
The optional cloud task schema has no reconstruction adapter in this contract.

`core::todo::task_journal::transfer` (implemented in
`src/decapod/core/task_transfer.rs`) adds explicit bounded custody transfer for
standalone yielded local tasks. A source transaction records the exact transfer
artifact and increments its revision; the shared task mutation boundary refuses
later mutations on that sealed subject. Artifact publication follows the durable
record and supports explicit byte-identical recovery. Import validates the source
checkpoint chain through the same pure journal verifier, binds GitHub repository,
receiver and source commit, then atomically creates the original task identity and
a local observed baseline. Foreign events remain nested source provenance inside
the canonical TODO stream, preserving their sequence numbers without pretending
they executed locally. No new datastore or lease service is added.

Only task records/history cross this boundary. Current verification artifacts and
pass timestamps are cleared; exact old bytes remain in the provenance record.
Destination revision advances, requiring fresh claim, orientation and proof.
Connected/shared tasks and any preexisting destination task/hash/history fail
closed. Operator acceptance of an independently obtained digest supplies source
trust. A content digest does not authenticate a sender; local source sealing cannot
prevent divergent clones or privileged writers from continuing. Global exclusive
custody would require an additional trusted authority.

`core::workunit` journals complete manifest snapshots in the canonical `workunit`
event stream. The JSON file remains the ignored, recoverable projection. Journal
commit precedes file publication; interruption can leave the projection behind
its durable head, which explicit recovery reconciles without changing proof.
Read-modify-write helpers serialize the whole operation; external prepared writes
require the expected journal generation. An identical operation retry is a no-op;
conflicting identity or predecessor reuse is an error.

`core::trajectory::execution` binds checkpoints to current repository material,
accepted intent and plan authority using existing material and validation-epoch
owners. Recovery and resume are separate operations. Restoring a manifest does
not authorize resumed execution or establish publication readiness. The full
validation and publisher remain the only source of their own readiness verdicts.

Atomic artifact publication syncs file contents before rename. On Unix it also
syncs the parent directory. A directory-sync error is an unconfirmed durability
outcome even if the complete new file is visible; recovery inspects the journal
and file instead of treating that error as proof of rollback. Other platforms
retain atomic visibility without a claimed directory-fsync guarantee.

## Current obligation evidence

`core::obligation::Derivation` walks dependencies iteratively on one canonical
broker-held read connection, with one captured time and memoized node results.
The existing Dactyl/SQLite storage lock keeps cooperating local writers outside
that read. Dependency readiness uses current derived results rather than stored
`obligations.status`; deep chains and diamonds need no recursive call stack or
cache mutation. Direct edge reads retain missing endpoints and cycles as
verification failures. Whole-graph inspection counts every stored edge, including
orphan sources. New obligations validate dependencies before transactional insert.

`plugins::health::derive_health_from_connection` reads claims and proof events
on that same connection. It never reads or updates `health_cache`. Health
inspection uses the same derivation before refreshing that advisory cache.
Exact claim IDs take precedence; subject aliases must be unique. Missing proof
state is unsatisfied, while malformed storage and ambiguous aliases remain
errors. No additional state store, daemon, or completion ledger is introduced.

## Proof and publication

Plans, claims, trajectories, workunits, obligations, context bindings, validation
epochs, and completion evidence describe different parts of the same work.
The proof layer checks their consistency and required evidence instead of
equating one successful command with completion.

Validation is bounded and returns explicit failures and supported recovery.
Full workbranch readiness binds the exact candidate, accepted target, applicable
profile, policy, and execution evidence. CI-local validation has a narrower
scope and cannot authorize publication. Candidate or authority changes can
invalidate earlier proof.

The strict source profile (`decapod.pr-readiness.v1`) retains the same required
check graph across native execution, Buildkite (`validation_buildkite_preflights`),
and independently accepted GitHub Actions execution
(`validation_github_actions_preflights`). In `src/decapod/core/validation_runtime.rs`,
`ProofConfiguration::verify_source_ci_authority` verifies candidate against accepted
target policy before `required_source_catalog_for_provider` selects
`Provider::Buildkite` or `Provider::GithubActions`, and `SnapshotHost` /
`snapshot::source_import` bind the accepted dual-root executor and recollect
measured workflow attempts and authenticated archives from the immutable source
branch. Provider choice changes only the evidence carrier while explicit source,
target, and complete-check requirements remain authoritative.
Provider details belong in [VALIDATION.md](VALIDATION.md).

The controller's finite source adapters are separate from the configured
project's reviewed inventory. `readiness_profile::required_source_catalog`
checks both before execution selection. A matching declaration cannot authorize
different compiled workflow or helper semantics; this case returns a typed
controller-support blocker rather than asking the agent to repin and repeat.
There is no independently pinned remote controller-bootstrap harness today.

Governed publication requires current readiness and uses a normal non-forced
push. Remote divergence requires reconciliation and fresh proof. Branch push,
pull-request creation, merge, packaging, release, and deployment remain
distinct external outcomes. The human supplies intent and reviews and merges
the prepared PR; the agent owns the engineering work and validation phase. The
checked validation push uses narrowly bound authorization rather than a separate
local operator-approval ceremony.

The dependency-free `assets/tools/ci_event_context.rs` distinguishes a real
change range from a verified ordinary branch creation at the captured accepted
tip. Only the latter emits `no_change=true`; workspace/pre-PR and ordinary update
contexts retain distinct immutable endpoints. The constitution workflow rechecks
the same accepted commit and tree before and after running its schema command.
This no-delta execution produces no measured candidate custody receipt.

## Optional Laya readiness assessment

`core/laya_readiness.rs` runs only after required deterministic proof succeeds.
`core/readiness_assessment.rs` owns the bounded production projection and common
binding types; `core/laya_protocol.rs` defines the external worker protocol.
Disabled mode is the default. Required mode needs the reviewed manifest and a
private, verified runtime registration. Only a current affirmative decision can
permit the already-authorized publication step; abstention and rejection block.
No replay fixture or model response establishes build, custody or merge authority.

## Architectural constraints

Decapod remains daemonless, local-first, and agent-operated. Supported mutations
require the applicable session, ownership, policy, and isolation gates.
Machine-owned state changes through the CLI or RPC; authored living-spec prose
is the explicit direct-edit exception.

Recovery preserves uncertainty and original evidence. A timeout, missing
projection, unreachable service, or interrupted client cannot establish that
an operation never happened. Unsupported repair and unresolved ownership stop
the affected transition for review.

## Delivery Plan

Changes to Decapod begin with the affected user outcome and contract. The agent
records scope and proof expectations, implements a bounded change in its claimed
workspace, updates the owning specifications, and checks the actual behavior.
Compatibility and migration consequences are reviewed before exact-candidate
validation and governed publication. Release and deployment require their own
evidence and authority after source readiness.

## Risks and Mitigations

- Misunderstood intent remains possible. Authored specifications and explicit
  unresolved questions make it reviewable before publication
- Coordination races can lose custody. Conditional mutations, leases, canonical
  events, and isolated workspaces reject or expose conflicts
- Crashes and remote timeouts can leave unknown outcomes. Durable operation
  identity and conservative recovery preserve that uncertainty
- Provider drift can invalidate proof. Reviewed profiles, immutable source and
  attempt bindings, and fresh final checks reject mismatched evidence
- Direct commands can bypass Decapod. The agent contract and human review remain
  necessary outside the runtime's enforceable interface boundary

## Foreground storage ownership and caller isolation

The caller-isolation requirement in issue #1476 applies to returned claim results,
persisted task assignees, and the metadata attached to each queued operation.
`group_broker::CallerContext` continues to capture the originating caller and
replace inherited identity/session fields in isolated command children. The
storage-owner transition does not dispatch CLI handlers inside the leader or
swap its process-global environment between callers.

The opt-in `DECAPOD_STORAGE_OWNER=1` path starts a supervised storage child owned by
the elected foreground broker. `storage_owner::Owner` opens the canonical
Dactyl connection once and retains it across successive proxy leases. The
connection is created, used, and dropped on the worker main thread because its
facade contains thread-local `Rc` state. A lifetime pipe ends the worker on
parent loss, even during SQL. Normal shutdown stops new leases and gives an
established lease up to five seconds to finish before killing/reaping a
nonresponsive worker.
There is no detached process or independently managed daemon.
Its lifetime is the current foreground election, not an authentication session.
The broker stops admission after 120 seconds or the configured idle period,
finishes the bounded active request, and drains storage for at most five seconds.
Callers in every worktree discover the canonical datastore's endpoint. An
initialized owner lets its isolated children omit redundant startup migrations;
the optimization is bound to the exact canonical database, and a lost required
owner is an error rather than permission to reopen locally.

All four canonical `db` factories discover the owner before acquiring a physical
sidecar lock. When the storage parent does not exist, discovery leaves secure
first-open directory creation to the normal factory rather than rejecting a new
database. Existing parents and storage files still undergo permission checks.
An isolated child retains its caller context and executes the
normal policy and audit code, while its facade forwards storage operations.
Reads of task backlog/status can use that same physical connection. One logical
stream lease owns transaction affinity until its last facade handle closes.
Same-thread, same-context nested handles reuse that lease; differing context or
access mode is rejected rather than silently inherited. Other callers queue.
Abandoned transactions are rolled back before another caller is admitted.

The shared sidecar guard protects file lifetime even while the owner is idle;
it holds no SQLite write lock. Election uses the separate stable broker.election
inode. SQLite transactions and the active stream lease provide mutation isolation.
Claim completion releases its lease before optional container preparation; a
claiming leader also releases its election before preparation. Maintenance bridges
and migration rollback hold exclusive lifecycle access across backup/restore.
Initial migrations precede owner creation. Unfinished transactions roll back and
temporary schema objects are removed before the next lease. SQL configuration,
attachment, connection-local counters in reads or writes (including stored view
definitions), and unsupported transaction controls are rejected; read-only leases
cannot disable query-only mode. Typed SQL failures survive transport unchanged.

Group requests have one 120-second queue/execution budget, a bounded kernel
admission backlog, bounded frame size, and a one-second request-read deadline.
Execution is serial in accepted order, without FIFO guarantees across concurrent
connectors or elections. A failed acknowledgement is activity, not an idle timeout.
Connection failure before any request bytes may retry admission; after send,
transport loss is UNKNOWN and does not automatically elect, fall back or replay.
Before launch, a durable UNKNOWN receipt binds request ID to arguments and caller.
A final receipt replaces it after completion. Same-ID retrieval returns a saved
result or uncertainty; a crash in the commit/receipt gap never causes replay.
This is conservative at-most-one launch per recorded request, not exactly-once
mutation. Operators must inspect uncertain persisted state before deciding on
new work. Command failure may follow partial commit and is also uncertain.

The owner remains opt-in through DECAPOD_STORAGE_OWNER=1 because its deliberately
restricted SQL facade and cooperative local scope should not silently change all
consumers. Normal CI exercises this path unconditionally in owner unit tests and
the eight-worktree, twenty-mutator and exclusive-claim broker regressions. Socket
probe failure is failure in these regressions. Physical-open instrumentation sits
at the underlying Dactyl open, not logical proxy creation. Both Linux and Darwin
normalize accepted sockets to blocking I/O before applying bounded timeouts.

core/local_socket.rs preserves short historical addresses and maps overlong
canonical paths to a SHA-256-derived directory under sticky /tmp. Private UID or
explicit shared datastore GID scopes that directory. It rejects unsafe existing
permissions, symlink/non-socket endpoints and live peers; cleanup checks endpoint
inode identity. Lock files remain beside canonical storage and are never unlinked.
This avoids both Linux and Darwin sun_path limits without shortening test roots
or masking permission/protocol failures. Empty runtime directories are reusable.

## Intent Traceability Read Model

## Acceptance observer capture boundaries

The read-only acceptance observer in src/decapod/core/flight_recorder/acceptance.rs correlates historical admissions and separately assesses retained capture completeness. Optional coverage binds the declared channels, operator custody, elapsed window, counts, indexes, actual agent end and process exit. Missing or incomplete coverage keeps historical observations while preventing a completed autonomous-run claim.

<!-- decapod:requirement REQ-INTENT-TRACEABILITY -->
`core/intent_reconcile.rs` derives a read-only reconciliation view from
`plan_governance`, `core/project_specs`, the spec manifest, and current
repository code fingerprints. It stores no secondary project authority and
requires no persistent database migration or agent scheduler. The calling
harness remains responsible for interpreting findings and proposing repairs.

## Bounded Immutable Impact Read

<!-- decapod:requirement REQ-INTENT-CHANGE-IMPACT -->
`core/intent_reconcile.rs` optionally reads an immutable ancestor commit and
the current HEAD through bounded local Git calls. It reuses
`core/project_specs::material_specs_change_between_refs` for authored versus
generated-only living-spec deltas, with the same canonical specification list
and material-body stripping rules. NUL-delimited change paths preserve renames
and whitespace. Oversized, unsupported or unavailable observations fail closed
or explicitly mark the impact incomplete. No new persistence, scheduler, proof
record or cross-document authority is introduced.

## Native inventory boundary

`core::storage_inventory` owns semantic measurement, sampling and redaction;
`DactylBridge::inspect_snapshot` delegates physical reads to released Dactyl's
bounded read-only transaction. CLI/RPC inspection dispatches before mutating
startup. Filesystem observations remain separate from SQL snapshot consistency.
Exact checkpoint/other totals and a distinct checkpoint sample avoid prefix
blindness, with shared scan/time/VM budgets. No retention or authority changes.

## Accepted executor and candidate source

The remote validation adapter separates the accepted executor revision R from
candidate source H. `validation_runtime/executor_contract.rs` captures R from
the accepted target’s immutable Git objects before provider dispatch. Its entire
helper, selector, aggregation and recipe closure must match the installed
controller. The candidate’s workflow, local-action and carrier-script bytes stay
independently pinned. Updating a reviewed inventory does not admit a new carrier
or remove a required check.

The existing source-CI carrier stages R separately and compiles its executor.
Fixed R commands build candidate H with H’s configured build inputs and execute
its tests. The integration preparation job packages the measured R helpers with
H’s built test artifacts; downstream workers authenticate that producer chain
rather than compiling a different verifier. Versioned custody binds executor and
subject identities before and after execution. The original controller imports
provider-authenticated results and rechecks the current source, target and full
expected graph before reporting readiness.

This is a reviewed-transitive-code boundary. Separate directories and closure
measurements prevent accidental authority substitution; they are not an OS
sandbox against hostile build scripts sharing the provider account. The trusted
provider importer compiles the pinned workflow, and its authenticated producer
records remain part of the trust model. Validation does not accept a candidate
CLI’s JSON as its verdict or install that candidate as its controller.

The protocol preserves strict single-root operation for the initial rollout
when the accepted base predates dual-root support. That path still requires H’s
helper closure to match the controller. Unknown carrier semantics, unsupported
R, and native-controller mismatches remain explicit blockers. A released binary
cannot acquire new protocol code merely because its repository source changed.

## Repository-declared local proof

Consumer repositories select `repo.pr-readiness.v1` through the canonical proof
configuration. `core/repository_profile.rs` checks complete discovered workflow
mapping, required commands and explicit execution declarations against reviewed
source and command digests, including `RepositoryExecution::platforms`
(`PlatformExecution` entries keyed by `CANONICAL_PLATFORM_KEYS`) and
`RepositoryExecution::resolve_for_platform`. `validation_runtime/repository_host.rs`
translates that reviewed local contract into the existing bounded native runner via
`command_invocation_for_platform` / `select_commands_for_platform`, resolving and
byte-measuring only the current host platform's reviewed executable and
`toolchain_files` and failing closed (`MISSING_PLATFORM_EXECUTION` /
`UNSUPPORTED_PLATFORM`) without fallback if the host platform is absent or
unsupported; it does not interpret workflow YAML or introduce an orchestration
engine. Every command runs in the frozen source snapshot, with byte-measured
declared tool inputs before and after execution and fresh accepted-target queries.
Source/configuration/tool/target drift invalidates proof.

The resulting `repository_local_readiness` scope attests those local commands,
not hosted workflow jobs, platform matrices or release/deployment execution. The
repository authors the semantic coverage and transitive toolchain declaration;
the kernel enforces freshness, execution and custody mechanically. Existing
Decapod source-CI adapters retain their stricter authority and cannot be downgraded
by a candidate switching to local proof. Unsupported remote/daemon operations
remain explicit limitations, rather than fabricated native evidence.

### External engine tooling

The repository-local proof host executes reviewed local commands only. Decapod
has no Dagger-specific engine adapter, authorization map, engine inspection, or
lifecycle integration. Agents may use Dagger through their own skills or project
CI outside this kernel. Such execution does not itself satisfy a Decapod proof
gate or replace independently required Buildkite execution evidence. Existing
native receipt custody and receipt-independent prerequisites remain unchanged.

### Optional CI-attested validation boundary

Validation establishes whether the agent's work has converged on the user's
declared intent and satisfies the conditions for integration. Assurance remains
bounded by the requirements and checks actually established. A later readiness
decision evaluates that result; the agent publishes through the applicable gate,
and a human merges.

`validation_runtime::snapshot::ci_attested` implements an opt-in alternative to
archive custody. The policy must equal the accepted target's policy, with
Buildkite validation enabled on both target and candidate. The existing compiled
check catalog remains authoritative. `snapshot_provider::public_buildkite` binds
complete successful native-job metadata to the exact repository, pipeline,
workflow, branch and commit. `readiness_evidence::buildkite_ci` verifies distinct
CI-attested observations bound to material, intent and check definitions.

The trust boundary is the configured CI executor and provider-owned HTTPS
metadata, rather than independently downloaded measurements of remote outputs.
No artifact, log, toolchain or binary measurement is invented. Projects without
an accepted CI-attested policy retain archive custody. This repository selects
the CI-attested policy in `.decapod/config.toml`; its activation still requires
maintainer acceptance and a controller containing the corrected adapter.

## CPU startup across separate executable pins

Laya installation metadata may include a separately hashed CPU companion.
`laya_runtime` checks canonical native executable identity and private bindings;
backend fallback follows the configured policy without granting readiness on an
unusable response. Local runtime-binding schema version 2 requires explicit
registration. Older registrations fail with re-registration instructions; model
manifests and historical proof bodies are unchanged.

## Supplemental Rust worker verification

`validation_runtime/rust_worker.rs` provides generic, explicitly declared Rust
proof prerequisites. It retains locked dependency execution, bounded processes,
source custody and recorded outcomes. These are deterministic project checks,
not an alternate post-validation model evaluator. This repository declares no
mandatory supplemental worker. Laya remains separately configured and optional.

## GitHub source preflight timings (#1400)

`validation_runtime::snapshot` uses monotonic timers around terminal provider
polling, custody collection, and the first terminal recheck. The snapshot host
writes an informational record in its private evidence directory. The runtime
copies that record to the final readiness evidence directory when available.
The existing provider identity, custody, and freshness checks retain their
normal error paths.

## Immutable target configuration in source CI

The accepted CI context action continues to bind workbranch pushes to the
regular committed configuration blob, exact checkout and accepted ancestry.
Its carrier bytes remain unchanged because the installed controller independently
pins them. A prepared Rust-only bootstrap migration is retained privately and is
not an active feature or proof of this PR. No Python implementation or runtime is
added. Actual candidate-command regressions remain Rust and invoke the existing
validator/projection interfaces. Neither context diagnostics nor CI-local checks
claim provider freshness or publication readiness.

The managed Dockerfile release refresh in `plugins/container.rs` changes only
the two release-bound ARG values. Its preservation of line endings, trailing
newline state, authored commands and blank lines keeps the projection verifier's
expected bytes consistent with actual command-level release validation. Existing
historical generator verification continues to bind earlier entrypoints to their
own immutable generator source rather than retroactively applying this template.

## Precise claim paths and unchanged trust

The bounded file-scope change addresses the disjoint-work portion of issue 1480.
Trust-grant administration remains unresolved and is not added by this change.
There is no new config trust mapping, elevation API, trust-row mutation or human
CLI requirement. Existing caller names and local approvals remain cooperative
assertions, not authenticated principals or independent proof of human consent.

`fleet_coord::declared_paths` recognizes bounded ASCII literal JSON file-set scopes.
Explicit footprint matching conservatively folds ASCII case on every platform;
Unicode scopes are rejected rather than assuming filesystem alias semantics.
`todo::add_task` rejects traversal/symlink scopes and avoids fuzzy consolidation
of explicitly scoped tasks. Claim/handoff overlap checks, fleet diagnostics and
`work_claim::from_todo_with_lease` use the same footprints. Legacy/invalid scopes
remain conservative. File sets do not bypass independent category ownership,
dependency, lease, shared-claim trust or approval gates and do not establish
verified isolated-worktree custody. Tests cover disjoint/intersecting/parent paths,
malformed declarations, unchanged shared-claim trust and journaled scopes;
source declarations are not a claim that tests have run.

## Task custody and observed checkout admission

The local claim/journal transaction in `core/todo.rs` retains exclusive task
ownership, dependencies, revision and lease generation while treating source
path/category overlap as metadata. Workspace creation selects the destination
branch's task before examining another actor's source branch. The version-one
`authoring_bindings` table lives in the existing canonical datastore, accessed
through `DbBroker` and Dactyl. `core/authoring.rs` observes registered Git and
filesystem identity, checks the live actor/lease, and commits binding plus audit
atomically. The same physical checkout cannot acquire incompatible active task
bindings, including under the same actor. Admission is rechecked at governed
CLI/RPC authoring entrypoints; it is not an OS write sandbox.

Repository-scoped cloud task state stays behind Dactyl and Propodus's trusted
identity/authorization boundary. Host-local checkout identities are never sent
as cloud authorization. The released compatibility task/event profile remains;
resource reservation, filesystem bindings, lease handoff and validated remote
completion are unsupported there. Local labels cannot grant cloud roles or
entitlements. Native RPC and hosted integration need their separate proofs.

## Immutable history recovery assessment

`core/governance_document/checkpoint_history.rs` contains the per-commit checker
shared by strict checkpoint admission and read-only JSON assessment. It binds
resolved base/head identities, classifies affected obligations and retains the
strict material, identity, parent-record and imported-lineage requirements.
`governance_document::record_history_recovery` records an observation in the
fresh workstream's carried obligations, under the existing document lock.
The source commit, tree and governance blob remain immutable; no database,
scheduler or second history authority is introduced. Source reauthoring and
current independent proof are distinct from reconstruction of past evidence.

## Datastore physical revision 2

Decapod retains one local SQLite authority and routes physical execution through
Dactyl. `core/schemas.rs::EVENTS_TABLE_SCHEMA_V2` retains event columns and proof
encodings while avoiding the duplicate nonunique `(stream,seq)` tree. The forward
`events.compact_sequence_index.v002` migration verifies both index definitions
under `BEGIN IMMEDIATE` and removes only the redundant tree. Missing uniqueness
is established additively; duplicate historical sequences reject the upgrade
without normalization. No historical payload, identity or hash is rewritten.
Freed pages are reusable; file shrink requires separately controlled maintenance.
The measured catalog and unresolved cross-backend contracts live in
`docs/datastore-v2/`; native Propodus RPC supports only a partial task model.

## Current evaluator boundary

Laya is the sole optional post-validation evaluator. Shared projection and asset
helpers contain no evaluator compatibility layer. `ValidationReport` exposes one
assessment field, `laya_readiness`; generic historical replay normalization is
unchanged. Retired model code and research corpora are absent from the current
source tree; their immutable history remains in Git.

## Guarded relational index compaction

`core::migration::migrate_compact_redundant_relational_indexes` runs one
`BEGIN IMMEDIATE` transaction over local `decapod.db`. For each of five
nonunique indexes it verifies exact index shape and the full ascending/BINARY
UNIQUE replacement before DROP. Category/risk-zone names already have UNIQUE
constraints; task-owner/dependency keys have matching composite UNIQUE
indexes; preferences use `UNIQUE(category,key)`. Runtime initializers stop
recreating redundant trees. Reverse-key indexes remain. No data or proof
encodings change; cloud PostgreSQL migration ownership stays with Propodus.

## Terminal setup over the managed cloud boundary

`src/decapod/onboarding.rs` owns terminal sizing, presentation, keyboard input and
terminal restoration. When both standard streams are terminals and opening
`/dev/tty` fails, setup reads from a duplicate of the inherited input terminal
and restores its saved mode on exit. Setup uses the terminal driver's timed
read for key-sequence continuations, so an incomplete sequence cannot block
after a PTY readiness notification.
`lib.rs::{enrich_repo_context_interactive,customize_setup,
review_setup}` collects a configuration draft; `prepare_init_directory_and_git`
and `run_init_apply` execute only after interactive approval. Changed configuration
is backed up privately before replacement. Preview and cancellation do not create
project state. Unattended initialization retains its direct execution path.

Cloud initialization then calls the accepted `bootstrap_cloud_session` and
`core::cloud_client::connect` path. Session custody and Dactyl transport retain
their existing owners. The terminal does not implement billing, duplicate account
policy, or grant authority from local settings. Errors leave setup non-successful;
the ready receipt follows successful service-confirmed access only. Real PTY
coverage verifies that reviewing/canceling cloud setup does not contact even the
loopback fixture service before consent. The six Unix PTY cases live in the
private `terminal_onboarding` module of `tests/cli_contracts.rs`, which the
finite source-CI CLI selector schedules. Declaring a standalone integration
target alone does not establish required execution.

## Validation proof lifecycle

Full validation has separate admission and terminal evidence boundaries. `core/validation_rules.rs` checks source/governance inputs before execution; rules requiring proof outputs run in `validation_runtime::run` only after the complete required suite has passed. The runtime passes its owned `CompletedReadinessEvidence`, bound to exact candidate, accepted target, source, configuration, plan, governance and trajectory. No prior prerequisite receipt or string marker can manufacture that completion. Terminal failures precede external readiness receipts and canonical completion history.

Both pre-execution (`core/validate.rs::get_current_task_type`) and terminal publication (`core/validation_rules.rs::evaluate_terminal_rules`) normalize task categories and task ID prefixes through `validation_rules::normalize_rule_task_type` (`feature`, `bugfix`, `refactor`, `docs`, `test`) and populate canonical Git references through `validation_rules::canonical_git_ref` (`refs/heads/<branch>`). Store lookups inspect only an existing `decapod.db` without creating sidecar databases or tripping unmigrated `todo.db` stubs, falling back to branch task-ID prefixes when local store rows are absent. Administrative categories (`code`, `cicd`, `secu`, `task`) map to `None` so built-in `task_types` rules remain applicable rather than exempted, while task-scoped and ref-scoped `EvaluationPhase::Publication` overrides filter against actual branch and task identity.

The terminal boundary shares the original invocation deadline. It checks the remaining budget around evidence reads and before issuing proof; native success files remain private until an atomic bundle publication that rechecks that deadline. Remote ready verdicts likewise stage privately before publication. A deadline expiry cannot turn completed checks into late publication authority.

A fresh worktree may lack the ignored context-capsule policy cache. The policy loader materializes and validates that cache when needed; its absence is not a missing source scaffold and must not trigger a rewrite of the committed specs manifest before proof. Missing tracked scaffold surfaces retain their repair path.

## Explicit managed project routing

`core/cloud_project.rs` owns bounded project-directory selection and the pending creation receipt. `SessionGuard` stores this auxiliary record under the same stable lock and exact checkout/service custody binding, without changing the credential record format or refresh state machine. `cloud_client::acquire` reuses accepted authentication; `connect` resolves the selected project after refresh. The todo factory uses that resolved data reference when opening the consumer connection. No data or authentication transport is implemented outside Dactyl.

The resolved native project also supplies the repository field of newly created tasks. Before the first possible write dispatch, the existing machine-private todo operation journal atomically binds the operation to a digest of its resolved service/project route. Preflight login and initial project selection retain the same operation ID; subsequent selection changes cannot replay an uncertain or successful write into another project. Older unknown records remain bound to their original canonical repository semantics. The real PostgreSQL consumer exposed the former Git-label write mismatch; that failed candidate supplies no successful native proof.

## Versioned cloud mutation receipts

The machine-private cloud todo receipt file uses a version-two envelope around its bounded records. Legacy flat arrays migrate under the existing stable file lock; array-only older clients cannot parse and rewrite the new envelope, so they cannot silently remove resolved-project bindings. This changes neither credential custody nor the server data protocol.

## PR 1666: accepted v0.143.2 source integration

`snapshot_provider::github_quota::GithubQuota` is shared by the existing Budget. Validated successful HTTP response hints pace cold GitHub locator discovery; known Buildkite envelopes retain their normal polling interval. The final binding and fresh-registry recheck remain authoritative after removal of a redundant earlier binding read.

## PR1666 current-master integration

The shared GithubQuota/Budget mechanism continues to pace only anonymous discovery, preserve final verification capacity, and honor bounded deadlines. Accepted custody and workunit runtime ownership changes remain in place; this integration adds no competing verifier or provider policy.

## PR1663 integrated storage behavior

The integrated `todo` module exports both accepted authoring/resource custody functions and component-aware journal verification. Keep initialized runtime ownership and task binding retirement alongside storage format guards, compact event reconstruction, content-addressed components and snapshot-consistent verification. The coordination kernel is the published0.144.1 source with only the previously scoped inert-placeholder repair; it does not contain or execute this proposed storage migration.

## PR 1662: accepted v0.143.2 source integration

`core::db_maintenance` centralizes capability admission against canonical accepted project configuration. `storage_lock` retains OS-backed descriptor custody, and Dactyl remains the physical backup/verification boundary. CLI and RPC dispatch this narrow surface before startup migration without adding a second datastore authority.

## PR1662 current-master preparation

The db_maintenance module resolves accepted canonical-repository policy and uses existing Dactyl and StorageLock primitives. It does not replace the datastore or migration authority. Retain current-master storage format guards, task custody, provider verification and runtime ownership while integrating this operation boundary.

## Bounded independent collection (#1573)

`snapshot_provider::github_quota` is advisory scheduling inside the existing
independent reader. It changes neither provider selection nor evidence authority.
The shared budget carries hints into custody/archive reads; actual source suites
and final exact identities remain owned by their existing verifiers. See
`docs/architecture/public-proof-collection.md` for the measured supported run.

## Required maintenance execution (#1568)

The existing `db_maintenance` owner still decides backend, canonical policy,
capability and task/worktree custody before the Dactyl operation. This follow-up
adds no policy engine. `tests/cli_contracts.rs` includes the standalone maintenance
module, and `.config/build/decapod.BUILD.bzl` supplies its source to the existing
required Bazel target. Consequently source-CI selects and executes those actual
boundaries instead of inferring coverage from unrelated green jobs.

## Published bounded SDK (#1667)

`Cargo.lock` owns the registry 0.16.1 SDK and `MODULE.bazel.lock` derives its
crate-universe mappings. Nix reads that same Cargo.lock; no separate package hash
or Nix input update is necessary. SQLite, Neon and default Supabase features
remain selected by the existing application facade. SDK resource budgets are
retained: SQL, parameters, decoded rows, wire bodies and deadlines fail closed.
No new connector policy interpreter, daemon, HTTP/3 or hosted runner is added.

## Diagnostic overrides and full readiness (#1659)

`validation_runtime::require_full_readiness_environment` is the shared admission
for full claims. The runtime invokes it before prerequisites or selection; CLI
and RPC full dispatch, workspace publication and current/historical validated
completion invoke the same owner. The originating local completion process checks
before broker handoff, and for `todo done --validated` prepares verification
evidence outside the exclusive group-broker lock (`todo::prepare_validated_done_handoff`
-> mode-`0600` request-bound handoff under `broker-runtime/` -> `verify::consume_prepared_done_handoff`
re-verified against canonical `validation_history` / local Git objects before the
transactional status update). `group_broker::CallerContext` carries and clears
diagnostic flags per request so worker scope cannot come from another caller, and
brokered child execution honors the caller's bounded `deadline_ms` rather than a
15s control clamp. `bounded_process::configure_child_nofile_limit` elevates soft
`RLIMIT_NOFILE` on Unix across `__project-check-worker`, migration validation,
tooling gates, and `CaptureWithCeiling` subprocesses. Partial project-prerequisite
and CI-local routes do not gain publication authority.

## Preserve accepted local verification policy (#1658)

`validation_runtime::load_project` reads the target's committed proof configuration
and calls `repository_profile::preserve_accepted` before provider selection when
that target uses repository-local proof. The existing contract owner compares
required commands, arguments, execution declarations and workflow coverage.
Additive required checks remain possible; replacement and profile substitution
fail with `ACCEPTED_REPOSITORY_CONTRACT_CHANGED`. Candidate review digests still
establish internal consistency, while the accepted Git target supplies policy
authority. No new policy interpreter, receipt store or service is introduced.

### Accepted source-definition binding

The local-profile branch also requires the candidate source-definition review
digest to equal the accepted target's digest. Discovery still independently
checks the actual bytes. This closes check-script replacement with an unchanged
command. The existing discovered validation inventory is the boundary; it is not
a claim to infer the semantic or transitive completeness of arbitrary commands.
Ordinary subject changes still require fresh source-bound execution. Changes to
inventoried validation definitions require a separately accepted policy revision.

## Observed workunit acceptance (#1660)

`validation_runtime` remains the complete proof producer and
`validation_history::finish_archive` owns canonical verification-journal append.
`workunit::transition_status` consumes that observed record and remeasures current
inputs rather than treating declared pass rows, file hashes or resumable custody
as completion proof. The existing workunit journal retains original generations;
its projection, execution binding and independently checked proof must all be
current at public consumption. Optional bounded, deduplicated input references
reuse the canonical record; there is no second receipt store.
See `docs/architecture/workunit-observed-proof.md` for migration and scope.

## Legacy TODO bootstrap boundary (#1657)

The existing migration owner classifies only a zero-byte regular TODO file with
no WAL/SHM/rollback sidecar as inert. It never opens, imports or removes that
placeholder, including when another subsystem triggers reconciliation. The
classification is captured once for source import/cleanup. Every uncertain TODO
artifact beside canonical task history remains guarded. General nonempty
versioned reconciliation is still unresolved; no second journal authority or
implicit projection rebuild is introduced.

## Explicit physical legacy reconciliation (#1657)

`core/todo.rs` exposes the versioned `journal reconcile-legacy` CLI contract;
`core/legacy_todo_recovery.rs` owns bounded review and physical archival. The
pre-migration dispatcher in `lib.rs` makes recovery reachable while normal
startup remains guarded. V1 accepts only an empty input or a byte-identical
complete canonical datastore copy, after verifying the copied canonical task
journal. It never imports rows, rebuilds task projections, replays mutations or
changes canonical SQLite bytes. Other historical layouts remain unresolved.

One bounded `legacy-todo-recovery-v1.json` record tracks prepared/committed
physical retirement, with a preserved `todo.db.legacy-recovery-v1.archive`.
This operation record is not a second task authority or completion receipt.
The review binds actual content, Unix file identities and modes, canonical
policy fingerprint and actor. Supported storage locks exclude cooperating
writers; SQLite sidecars require quiescence. Prepared recovery fences ordinary
startup even after the legacy filename disappears. Resume remeasures the same
inputs; changed policy or canonical bytes leave preparation unresolved rather
than guessing an outcome. Only one retirement per store is supported in V1.

## Nix release eligibility (#1626)

The existing `.github/workflows/nix-flake.yml` owner and packaging gates inspect
immutable Git parents and subjects. A one-parent squash/linear release uses its
own subject; a two-parent release merge uses parent two's subject. Both retain
the existing release prefix and reject root/octopus or non-release histories.
This is packaging eligibility under the accepted workflow, not a replacement for
kernel validation or an independently authenticated completion judgment.

The credential-free publication owner still requires a native GitHub-hosted
protected-master push. Nix checks the locked toolchain, builds and smoke-checks
both supported native systems, with an additional Linux reproducibility check.
Only the separate authenticated publisher can write Cachix after those jobs
succeed. No new runtime, service, policy interpreter or release authority exists.

The finite adapter in `core/readiness_profile.rs::reviewed_workflow_digests`
explicitly pins the reviewed Nix workflow bytes. The squash-gate change updates
that single compiled pin after reviewing triggers, jobs, matrices, actions and
source predicates; no required job or provider is removed. A declaration digest
cannot override the compiled contract. An older installed controller that does
not support these bytes cannot gain authority merely from candidate repinning;
independently accepted controller support is still required for full native
readiness. Existing accepted-executor tamper tests remain unchanged. The initial
hosted consumer run rejected eleven fixture setups at the old Nix pin, rather
than establishing the later admission assertions; fresh execution must verify
the reconciled candidate.

## Canonical local Git proof (#1069)

The existing `repository_profile::RepositoryContract` review digest optionally binds canonical local Git target authority. `workspace::resolve_readiness_repository` keeps that identity distinct from cloud GitHub identity, requiring a reviewed local contract already committed on the canonical accepted branch. `RepositoryHost::canonical_local` reuses the sealed snapshot verifier and fresh ref observations; no daemon, parallel policy engine or datastore is added. `validation_history` preserves exact local scope and checks target movement. Native strict source proof and provider requirements remain intact.

## Concurrent isolated authoring and combined-candidate admission (#1469)

The `todo.claim` RPC handler uses the normal session gate and
`core::todo::claim_task_with_lease` with the authenticated actor. The
handler carries the underlying conflict in the existing RPC refusal
envelope. The claim transition continues to own arbitration and storage
routing, and workspace admission checks authoring custody separately.

Concurrent authoring across isolated worktrees separates task custody, isolated editing, and shared integration/release admission without introducing a global source lock:

1. **Advisory source overlap vs. enforced custody/resource fencing:** `core/fleet_coord.rs::detect_overlaps` emits `enforced = false` (`advisory_category_overlap`, `advisory_scope_overlap`, `advisory_path_overlap`) for source categories and repository path declarations, while setting `enforced = true` (`resource_reservation`) only for named shared resources (`resource:release`, `resource:integration`, `resource:integration:<branch>`). `core/todo.rs::claim_task_with_lease` admits distinct tasks across overlapping source footprints with `integration_readiness = "combined_candidate_reconciliation_required"` while rejecting duplicate exclusive claims on an active task lease (`status = "conflict"`, `lease_state = "active"`) and competing shared-resource reservations (`conflict_class = "shared_resource"`, `resolution = "wait_for_resource_custody"`).
2. **Checkout custody without transcript trust:** `core/workspace.rs::claim_branch_scoped_open_tasks` and `core/authoring.rs::{admit_authoring, check_authoring}` bind each active lease to at most one registered worktree (`AUTHORING_CHECKOUT_OCCUPIED`, `AUTHORING_TASK_ALREADY_BOUND`, `AUTHORING_CUSTODY_STALE`, `WORKSPACE_SECONDARY_CUSTODY`). A fresh actor without the first agent's transcript observes live claims via `decapod todo fleet` / `decapod todo list`, cannot hijack A's task or worktree, and either claims a separate permitted task or yields with a typed blocker. `core/authoring.rs::enforce_shared_resource_available` fences `workspace.publish` and `release.lineage_sync` (`SHARED_RESOURCE_OCCUPIED`) without blocking unrelated isolated worktree authoring.
3. **Combined-candidate execution and target freshness:** Locally green isolated worktrees and clean textual Git merges never discharge joint proof. `core/validation_runtime.rs` and `core/validation_history.rs` execute required source checks against the exact combined head and accepted target, withholding `native-readiness-receipt.json` and blocking `todo done --validated` / `workspace publish` on incompatible producer/consumer interfaces or contradictory shared behavior until repaired and revalidated on the exact combined commit. When another branch lands first and advances the accepted target, prior receipts become stale (`STALE_ACCEPTED_BASE`, `WORKUNIT_PROOF_STALE`) until rebased/merged onto the new accepted target and revalidated. `tests/concurrent_worktree_integration_1469.rs` exercises all three scenarios end-to-end through the actual `decapod` binary and isolated Git worktrees.

## Public BYOA, metacognition, and coordination book narrative (#1789)

The public mdBook documentation under `docs/book/src/` (`index.md`,
`introduction.md`, `mental-model.md`, `quickstart.md`, `concepts/agent-first.md`,
`concepts/interoperability.md`, `concepts/constitution.md`, `concepts/mcp.md`,
`workflows/single-agent.md`, `workflows/multi-agent.md`, `SUMMARY.md`) and the
corresponding pointer in `README.md` document Decapod's existing repo-native
governance kernel architecture without adding runtime code or altering
`docs/agent/*` contracts.

Every documented boundary maps directly to existing binary surfaces and tests:
BYOA discovery and negotiation via `decapod rpc --op interop.manifest`,
`interop.negotiate`, and `interop.project` (`src/decapod/core/interop.rs`,
`tests/interop_conformance.rs`); Human -> Agent -> Kernel custody via
`eval`, `docs ingest`, `session acquire`, `session handshake`, `todo`,
`workspace`, `govern`, and `validate` (`tests/doc_alignment.rs`,
`tests/contract_conformance.rs`); lease/overlap coordination via `todo claim`,
`todo renew`, `todo handoff`, `todo yield`, and `todo fleet`
(`tests/unit/core/fleet_coord_tests.rs`); decision-time orientation and
bounded reflection via `infer orientation --reflection` and `mentor.obligations`
(`tests/infer_precision.rs`); subordinate reference usage of the embedded
Constitution (`decapod constitution get/search`, `decapod govern capsule query`);
and repo-native Local (`decapod.db`) vs Cloud (Dactyl-routed task custody,
`tests/cloud_managed_session.rs`) parity. No automatic merge arbitration,
always-on daemon, or unimplemented MCP server capability is claimed.

## Integrity-preserving merged journal reconciliation (#1780)

`src/decapod/core/governance_document/merge_reconcile.rs` implements
`core::governance_document::reconcile_merge`, exposed via
`ArtifactsCommand::ReconcileMerge` in `cli.rs` and `lib.rs`. Instead of parsing
potentially mixed working-tree JSON after a line-based Git merge, it reads
canonical `.decapod/governance.json` blobs directly from immutable `HEAD`,
`MERGE_HEAD`, and `merge-base --all` commits under `with_lock` after checking
`ensure_ungrafted`.

Two ancestry modes are supported:
- **Same PR workstream** (matching `change.id`, `base_commit`, and normalized
  `target_base`): 3-way merges `baseline`, `claims`, `resolutions`, `epochs`,
  `recursive_passes`, `legacy_*`, `plan`, `checkpoints`, `trajectory`, and
  `custody` events/trajectories, re-validates loops, clears changed or
  trajectory-invalidated `validation` receipts, and recomputes canonical
  `proof_status`, `verdicts`, and `artifact_hash`.
- **Accepted target merge** (distinct `change.id` or no `change` where
  `MERGE_HEAD` is an ancestor of the accepted `target_base` ref): retains
  `ours`'s complete active workstream journal and proof posture while 3-way
  merging newly accepted `baseline.policy` and unretired `baseline.unresolved`
  entries and clearing stale `validation` receipts when trees differ.
Any conflicting unaccepted PR identity, mismatched `base_commit` / `target_base`,
deleted active journal, or conflicting check status fails closed without
mutating `.decapod/governance.json`.

## Projection performance budgets, degraded mode, and retention-stable receipts (#1734)

Read-only source, event, and worktree projections remain strictly decoupled from visualization concerns (zero UI dependencies or display-specific state machines in the Decapod kernel) and never disrupt concurrent governed writers:

1. **Covering SQLite indexes and bounded read access:** `core/schemas.rs::EVENTS_TABLE_STREAM_SUBJECT_SEQ_INDEX` (`idx_events_stream_subject_seq` on `events(stream, subject_kind, subject_id, seq) WHERE subject_kind IS NOT NULL AND subject_id IS NOT NULL`) installed by `core/events.rs::ensure_tables` eliminates SQLite temp B-tree sorts and cross-subject stream scans for subject-scoped cursor replay while omitting NULL-subject streams from the B-tree, complementing `idx_events_stream_seq_unique(stream, seq)`. `core/events.rs::actors` executes `SELECT DISTINCT actor FROM events WHERE stream = ?1 ORDER BY actor ASC` directly instead of materializing full stream payloads. `core/db.rs::db_connect_readonly_bounded` opens strictly read-only (`AccessMode::ReadOnly`, `StorageLockMode::Shared`) fail-fast observer connections without long retry loops so read clients never queue behind or starve governed writers.
2. **Measured-baseline budgets and explicit degraded mode:** `core/projection_budget.rs` (re-exported via `core/projection.rs`) enforces `ProjectionBudget` (`max_rows`, `max_response_bytes`, `max_scan_rows`, `max_worktrees`, `max_files_per_worktree`, `max_wall_time_ms`, `reader_lock_timeout_ms`) with hard kernel safety ceilings (`HARD_MAX_*`) and defaults calibrated from real measured runs (`tests/projection_performance_budgets_1734.rs::projection_performance_baseline_benchmark_1734`: 10,000-event store bounded to 179 KiB / 146 KiB peak batch at p50 = 3.93–4.99 ms vs 7.04 MiB / 33–44 ms unbounded; indexed subject query p50 = 743 us vs 1210 us unindexed; 4 concurrent WAL writers shifted p50 58–62 us -> 70–77 us with zero writer errors alongside 4 continuous read clients; 25-worktree dirty sweep hit the 500 ms wall budget at 19 worktrees / 517 ms -> default `max_worktrees = 24`). Exceeding any budget, encountering reader lock contention, or presenting a cursor behind the retention floor transitions the page to `ProjectionStatus::Degraded` with typed `DegradedReason` diagnostics (`ResponseByteBudgetExceeded`, `ScanBudgetExceeded`, `WorktreeBudgetExceeded`, `FileEnumerationBudgetExceeded`, `WallTimeBudgetExceeded`, `CursorBehindRetentionFloor`, `ReaderContentionDeferred`) without silent truncation or false completeness.
3. **Retention-stable logical receipts and lock-free worktree enumeration:** `core/projection_budget.rs::{project_events_read_only, project_events_on_conn}` hashes recursively key-sorted canonical reconstructed logical events (`canonical_json_bytes`), making `content_sha256` and `window_receipt_sha256` bit-for-bit invariant across `core/storage_compaction.rs::{apply_v2_compaction_migration, gc_unreferenced_components, reclaim_pages_explicit}` and across `apply_bounded_event_retention` for retained windows. Explicit cold-window retention writes a chained cryptographic `EventRetentionAnchor` under `meta(namespace='event_retention', key=<stream>)` without renumbering surviving sequences, and `core/events.rs::append_on_conn` consults that floor only when a stream is empty so post-retention appends stay strictly monotonic with zero hot-path query overhead. `project_worktrees_read_only` runs all Git commands with `GIT_OPTIONAL_LOCKS=0` and bounded timeouts so multi-worktree observation never acquires index locks against concurrent agents.

## Compact storage v2 floor reconciliation (#1739)

`core::storage_compaction::{v2_format_metadata_needs_floor_upgrade,reconcile_v2_storage_format_metadata,stamp_storage_format_metadata}` compute `max_semver_floor` so `storage.min_reader_version` and `storage.min_writer_version` never fall below `0.144.2` on v2 stores (`storage.format_version = 2`), while preserving higher valid floors and leaving unmigrated v1 stores untouched until migration `1200` runs. `core::migration::schema_upgrade_pending` checks `v2_format_metadata_needs_floor_upgrade` so `check_and_migrate_with_backup_report` holds the exclusive storage lock and backup across legacy `0.141.0 -> 0.144.2` restamping, and `core::events::ensure_tables` reconciles on write-side initialization. Backwards-compatible reads and writes for `>= 0.144.2` binaries (`STORAGE_FORMAT_VERSION = 2`, `TODO_SCHEMA_VERSION = 18`) remain intact with no incompatible DDL or trigger additions.

## Broker writer incarnation provenance (#1783)

`DbBroker::build_event` (`src/decapod/core/broker.rs`) captures `WriterIncarnation::current()` on `pending` write audit events without adding external crate dependencies. On macOS, `RealIncarnationProbe` reads `libc::proc_pidinfo` (`PROC_PIDTBSDINFO`) process start timestamps (`pbi_start_tvsec`/`pbi_start_tvusec`), `kern.bootsessionuuid` via `libc::sysctlbyname`, and `libc::gethostuuid`. On Linux, it reads `/proc/<pid>/stat` field 22 (`starttime`), `/proc/sys/kernel/random/boot_id`, `/etc/machine-id` (or `/var/lib/dbus/machine-id`), and `/proc/self/ns/pid`, falling back safely to `None` / `ProcessProbe::Unverifiable` when unavailable.

`assess_writer_liveness` establishes `WriterLiveness::Stopped` only when provenance is complete and either (a) the current boot incarnation (plus host ID and PID namespace when applicable) matches and the PID is absent/zombie (`ESRCH` / `SZOMB` / `Z`) or running with a different `writer_start_id` (proving PID reuse), or (b) `writer_host_id` matches the current host and `writer_boot_id` proves a different prior boot incarnation. Neither event age alone nor a bare PID check without start-identity and boot/host correlation ever proves writer termination.

## Claim and workspace actor gating (#1737)

`core::authoring` owns `is_missing_or_unknown_actor`,
`authoring_actor_required_error`, and `has_real_actor_checkout_custody`, shared
across `core::todo` and `core::workspace::ensure_workspace` so claim admission,
branch-scoped workspace creation, and checkout binding enforce one uniform actor
contract. `core::todo::claim_task_with_lease` routes eligible legacy
`"unknown"` claims through `force_release_assignment` (`unknown_actor_adopted`)
inside the existing `with_task_journal` transaction, preserving monotonic lease
generations and journal checkpoints.

Unit coverage in `tests/unit/core/todo_tests.rs` and black-box CLI coverage in
`tests/todo_enforcement.rs` exercise `init --proof --no-ci --isolation-mode worktree`,
read-only command preservation without `DECAPOD_AGENT_ID`, `"unknown"` / empty
rejection across `todo claim` and `workspace ensure`, legacy `"unknown"`
recovery with and without `authoring_bindings`, and cross-owner isolation
between real actors.

## Read-only acceptance correlation (#1757)
`core::flight_recorder::acceptance` extends the current flight recorder rather
than adding a governor or agent runtime. Bounded sibling-file reads verify
artifact digests and event ordering. Source-specific reducers correlate actual
Pi calls, native plan/observations/receipt material, task/workspace custody and
separate Git/GitHub subject snapshots. The existing readiness-evidence verifier
checks captured suite consistency. Trusted host provenance remains explicit;
source labels and hashes do not authenticate a producer.
Essential kernel calls join actual in-flight Pi bash calls, and actual tool IDs
must match provider tool requests. Repair requires a new model request and tool
start after the failed tool's feedback returned; controller work and prewritten
same-call repair cannot establish autonomous correction. New validation clears
prior publisher applicability; later source/base movement preserves history
while requiring new applicable publication evidence. Output grants no authority.

## Source-grounded current enforcement map (#1069)

`docs/architecture/continuous-governance-implementation-map.md` now distinguishes
the accepted0.145.6 kernel from pending recovery and separately accepted Nix
source, and binds hosted
observations to their actual head, accepted base and declared scope. Canonical
validation, observed workunit proof, request-local diagnostic denial, task custody
and historical completion remain existing authority owners. The map introduces
no new engine, store, daemon or authority interpreter.

The complete native runtime integration, ten-worker A-H demonstration,
independently authenticated exception/cloud authority and compatible split-store
workunit convergence remain missing. Native GitHub source diagnostics cannot
replace configured provider proof or authorize a different candidate. Existing
SQLite semantics remain the foundation; a facade or registry upgrade does not
satisfy an older no-SQLite-engine proposal by assertion.

## Accepted v0.146.0 audit reconciliation

This map now uses accepted master `e9c40e929ee33aa5443c38b57276f96111db0b92` and the installed 0.146.0 kernel. The accepted #1699 bounded escalation CLI/RPC reference is implemented and covered by its exact-source execution; it is not complete external runtime adoption, semantic reasoning proof or the ten-worker A–H demonstration. Prior baseline paragraphs remain historical audit context. Pending #1697 physical recovery and #1702 canonical local-target admission are kept separate from accepted enforcement until individually verified and merged. Source-CI diagnostics do not substitute for the unchanged full native provider contract.

## Source-CI archive delivery

The existing preparation carrier may restore only Bazel's content-addressed
SHA-256 archive subtree. Accepted-master pushes populate provider-scoped entries;
other events restore only. Extracted repositories, build outputs and evidence
remain outside that cache. Bazel verifies bytes on reuse; a cache hit does not
authorize a test result. Changed carrier acceptance requires an independently
released controller, with complete baseline/provider proof still outstanding.
This infrastructure work preserves PR #1575 and does not reconcile Laya policy
inside a candidate-controlled validation definition.

## Target-scoped deployment closure (#1740)

`repository_profile::resolve_target_closure` resolves a selected target's transitive `depends_on` closure plus any additional targets whose `shared_inputs` prefixes/globs (`matches_shared_input`) intersect `<accepted_base>..HEAD` changed paths (`ApplicabilityFacts.changed_paths`), failing closed on unknown targets (`UNKNOWN_DEPLOYMENT_TARGET`), dependency cycles (`DEPLOYMENT_TARGET_CYCLE`), invalid patterns (`REPOSITORY_CONTRACT_INVALID`), or missing diff context (`MISSING_SHARED_INPUT_DIFF_CONTEXT`). `repository_profile::required_catalog_for_target` builds `Obligation`s solely for commands in the resolved closure while recording excluded commands as `StageDispositionKind::NonApplicable` (`out_of_target_scope_no_assurance`) and binding the resolved scope into `definition_digest` and `RequiredCatalog.source_inventory_digest`. `RepositoryHost::select_commands` verifies platform compatibility (`INCOMPATIBLE_TARGET_EXECUTOR`) and installed executables only for targets in `resolved_targets`, allowing a Linux-only slice to run without unrelated macOS executables while full validation (`options.target == None`) remains unchanged.

## Workspace diagnostic composition (#1071)

`src/decapod/core/workspace_diagnostic.rs` composes the canonical repository
policy resolver, checkout and task custody readers, governance artifact
inventory, historical validation reader, and optional GitHub readback.
It projects local operation eligibility and proof applicability from those
owners without introducing another admission authority.

## GitHub review observation (#2054)

`core::workspace_diagnostic` queries GitHub review state after the existing
PR identity and required-check readback. A matching open PR, head, accepted
base and URL bind the review observation. On that same path, the diagnostic
reads active GitHub rules for the accepted branch and reports the ruleset IDs
that restrict ref updates. The final local policy and checkout checks discard
both observations if inputs change during diagnosis.

## Workspace prune inventory (#2034)

`core::workspace::prune_workspaces_report_with_process_dir` keys Git's
worktree snapshot by normalized path and derives active task references once
before scanning managed directories. The first Git record wins for a
normalized alias. The lookup feeds the existing process, claim, ownership,
branch, and cleanup checks.

## Selected work and actual behavior

The selected-work model in `core/intent_reconcile/selected.rs` reads explicit accepted Git roots and reconciles them to existing task obligations. Root mapping, the bounded equality and inequality consistency check, and actual required application checks give separate results. Independent checks cover missing audit behavior and incompatibility in a combined source tree. Unrelated backlog remains outside the selected work.

Use the canonical task-scope parser upstream. Legacy scope repair is limited to the known projection and preserves the prior journal before reauthorization.

## Release projections and source template authority

`core::release_projection_drift::verify` reuses `entrypoint_integrity::preserves_source_entrypoint_versions` for Decapod source development rather than implementing another version exception or template reader. In that mode the expected entrypoint is its immutable release-head blob, and the working entrypoint must equal it byte for byte. The existing predicate independently validates canonical committed source templates, repository origin, ungrafted ancestry, policy opt-in and version-bound fingerprints. Other repositories retain the binary-release rendering path. Immutable release classification, staged/working change inventory, exact Dockerfile/spec/manifest hashes and all other-field comparisons remain required.

The standalone `assets/tools/release_projection_drift.rs` wrapper links the ordinary Decapod library while compiling the shared verifier. Its source-version predicate must therefore be available across that crate boundary; it remains a read-only helper, not a grant. The shared projection fixture accepts an existing source root, while library-only lineage tests supply the existing published-root fixture from `entrypoint_integrity/history/tests.rs`.

The full Supabase-enabled library execution caught a test-fixture identity omission: the release-version helper must retain the canonical Cargo package repository field when it reuses the existing published-root source fixture. The correction changes fixture construction only; origin, ungrafted ancestry, committed template and immutable entrypoint checks remain strict. Prior failed candidate eee794ba and actual job136182283538 remain preserved.

Release projection integrity and retained observer-run completeness are separate proof surfaces. A successful version-only comparison cannot turn missing run boundaries or incomplete tool observation into an autonomous-admission claim; the existing acceptance observer retains that judgment. Preserving source-entrypoint versions grants no observation coverage.

## Independent raw-input decoding boundary

`tests/fixtures/interop_strict_json.py` remains an independent, same-host Python decoder with no Decapod import or storage access. It now checks Unicode scalar strings/keys, finite integer overflow and the native 127-container depth limit after unique-key parsing. `tests/fixtures/interop_json_vectors.v1.json` preserves raw parameter strings; the existing unfiltered `tests/interop_conformance.rs` target compares actual native rejection reasons and legitimate projection execution. The existing Bazel target declares both compile-time data inputs explicitly. No production parser, policy engine, proof producer, workflow or required test recipe is replaced.

The encoding profile and independently retained agent-run coverage remain separate. Matching decoder reasons proves only the declared raw-input interpretation scope; it cannot substitute for required run boundaries, tool observations or the actual agent closing event. Missing observer coverage remains unknown even after every encoding vector passes.

The independent JSON encoding vectors remain a bounded parser compatibility check alongside accepted recorded-instruction readiness in `src/decapod/plan_governance.rs`. Agreement on Unicode, finite numbers, duplicate keys and nesting cannot converge unresolved instructions, satisfy spec review, or confer current publication authority.

The accepted v0.154.0 package epoch (`0f44f780`) is integrated before encoding validation. The conformance harness obtains executable identity through the documented read-only `decapod system version` command; unsupported top-level version flags are not execution evidence. Native regeneration supplies the current release projections, while the independent decoder and all pinned raw inputs remain separate from authorization and full native admission.

## Release-only inventory transitions, CI ergonomics, headless Podman, and badge (#1838, #1417, #1023)

- **Release-only `repo.pr-readiness.v1` qualification (`src/decapod/core/repository_profile.rs`)**: `verify_accepted_transition` invokes `qualifies_release_only_inventory_transition` when `commands_preserved == true` and `candidate.reviewed_commands_digest == accepted.reviewed_commands_digest`. It computes the exact Git-tree `SourceInventory` digest at `accepted_base_sha` using the shared discovery roots and bounds from `src/decapod/core/init_reconciliation/mod.rs` (including the `rust-toolchain.toml` symlink alias rule and `MAX_ENTRIES`/`MAX_DEPTH`/`MAX_FILE_BYTES`/`MAX_TOTAL_BYTES`), verifies zero reviewed-source changes on the candidate relative to `accepted_base_sha`, walks up to 16 first-parent ancestors (`git rev-list --first-parent --max-count 16`), and qualifies only when the sole reviewed-source change between the matching ancestor and `accepted_base_sha` is a strict SemVer `X.Y.Z` bump of root `[package].version` in `Cargo.toml` and the matching root `[[package]]` entry in `Cargo.lock` (when present).
- **Pending target-movement preflight check (`src/decapod/core/snapshot_provider/automatic.rs`)**: `wait_for_source_runs` periodically calls `verify_pending_accepted_target` (`ACCEPTED_TARGET_RECHECK_INTERVAL = 60s`) to fail fast with `STALE_ACCEPTED_BASE` when the remote accepted branch advances mid-run.
- **Public-boundary privacy preflight (`src/decapod/core/validation_runtime/publication_privacy.rs`)**: Wired into `validation_runtime::run` before adapter selection, scanning authored commit messages and diffs (`<accepted_base>..HEAD` and `<accepted_base>...HEAD`) against optional local private deny rules (`.decapod/data/publication-deny.txt`) and repo-configured `[governance].publication_deny_identifiers`.
- **Headless macOS Podman VM startup (`src/decapod/plugins/container.rs`)**: `verify_headless_podman_machine_args` and `start_podman_machine_quietly` enforce that automatic/diagnostic startup paths never pass `--log-level=debug`/`trace` or `--gui` and scrub `PODMAN_LOG_LEVEL`/`CONTAINERS_LOG_LEVEL`.
- **Decapod README badge (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `assets/badge/decapod-governed.svg`, `README.md`)**: `InitConfigSection.readme_badge` defaults to `true` (`decapod init` idempotently syncs the versioned badge into unprotected `README.md` files unless opted out via `readme_badge = false`), and `assets/badge/decapod-governed.svg` provides a static accessible SVG badge linked from `README.md`.

## Houseboat Core Modules, Darkmatter Contract, and TypeScript/Pi Bindings

- **`src/decapod/core/mooring.rs` (`#855`)**: Implements `CollaborationContract`, `ArtifactProvenance`, `DisengagementRecord`, `MooringEnforcementRequest`, `MooringVerdict`, and `MooringRegistry`. Explicit forbidden operations override allowed operations; data boundaries reject path traversal; external artifact import/publish verifies both `content_sha256` and `wrapper_sha256` against verified obligations so wrapper-metadata tampering cannot bypass verification; revocation and disengagement are idempotent and recorded in `audit_trail`.
- **`src/decapod/core/houseboat.rs` (`#852`-`#854`, `#856`-`#859`, `#657`, `#1367`, `#1630`, `#1711`)**:
  - `FleetCoordGraph` (`#852`): typed edge graph (`FleetEdgeKind`), Kahn cycle detector on `DependsOn`/`DerivesFrom`, admission evaluation, and `evaluate_combined_merge_gate` against `CombinedReconciliationProof`.
  - `WorkspaceLifecycleMachine`, `HabitatManifest`, and `detect_leaked_resources` (`#853`): deterministic state transitions (`Provisioning -> Active -> Canceling/Abandoned -> Teardown -> Recovered/Terminated`), dirty-worktree non-force preservation, reproducible input-hash manifests, and leak classification across containers, mounts, services, temporary credentials, and orphan worktrees.
  - `DriftPolicyConfig`, `evaluate_seaworthiness`, and `SeaworthinessRemediationLoop` (`#854`): project-configurable severities and warning thresholds, semver/sunset checks for toolchains and deprecated APIs, and bounded proposal-only remediation preserving confidence and uncertainty notes.
  - `DurableJournal` and `reconcile_machine_journals` (`#856`): SHA-256 hash-chained journal spanning `Todo`, `Workunit`, `Capsule`, `Lease`, and `Proof` domains with idempotent replay, uncommitted-tail preservation, checkpoints, and conflict-surfacing multi-machine sync.
  - `MotionAdjudicator` (`#857`): evaluates `WorkunitMotionSnapshot` for premature implementation, out-of-scope edits, stalled retry loops, and authority/motion projection divergence, emitting bounded recovery proposals that preserve proof gates.
  - `classify_dependencies`, `recover_partial_write`, and `evaluate_exit_degraded` (`#858`): separates critical failures (`OperationalState::StoppedRecoverable`) from optional losses (`DegradedMode::{CloudUnavailable, ContainerUnavailable, ProviderUnavailable, ToolingUnavailable}`), handles idempotent staging recovery, and enforces repository health + recovery evidence before leaving degraded mode.
  - `ResourceBudgetLedger` (`#859`): principal-level ceiling + per-child limit enforcement, monotonic fence tokens, `ReservationState::UncertainHold` immune to expiry auto-refund, authoritative `reconcile_outcome`, and `BudgetForecast` with explicit assumptions and confidence.
  - `KnowledgeAttestation` (`#657`), `reconcile_after_crash` (`#1367`), `run_local_storage_compaction_benchmark` (`#1630`), and `validate_darkmatter_snapshot` (`#1711`).
- **Consumer & harness surfaces (`#1711`, `#1277`)**: `docs/architecture/darkmatter-readonly-contract.md` + `tests/fixtures/darkmatter_readonly_snapshot.v1.json` specify the read-only cockpit contract; `bindings/typescript/` (`@decapodlabs/decapod-client`) and `packages/pi-decapod/` (`@decapodlabs/pi-decapod`) implement pure-TypeScript process/RPC bindings and Pi lifecycle hooks verified with `tsc --noEmit` and `node --test`.
- **Verification**: `tests/houseboat_engine.rs` exercises all Houseboat subsystems, real SQLite compaction/recovery/downgrade refusal, offline multi-provider/non-Rust/monorepo/version-skew init matrix (`#1024`), Darkmatter CLI fixture verification, and a 3-worktree combined-candidate negative control (`#1763`).

## Wave 7 Shard A: CI Topology, Manifest Layout, Codebase Contract Refresh, and Non-Buildkite Qualification (#1079, #1122, #1047, #1134, #1388, #1626, #1672, #1879, #1890, #1573)

- **Manifest ownership (`src/decapod/core/project_specs.rs`, `src/decapod/core/validate.rs`, `src/decapod/core/release_projection_drift.rs`)**: `LOCAL_PROJECT_SPECS_MANIFEST` moves from `.decapod/managed/specs/.manifest.json` to `.decapod/managed/.manifest.json` (`#1079`). `resolve_specs_manifest_path` and `read_specs_manifest` preserve backward-compatible read fallback to `LEGACY_PROJECT_SPECS_MANIFEST`, while `refresh_specs_manifest` writes the canonical root manifest and removes any stale legacy file.
- **Bounded source-derived spec contracts (`src/decapod/core/project_specs.rs`, `assets/tools/source_ci/material-specs.sh`)**: `CodebaseContractSnapshot` scans significant repository paths deterministically (without reading Cargo version numbers, preserving `release_projection_drift` stability on version-only cuts) and updates `` in each spec during `refresh_specs_from_codebase` (`#1122`). Both Rust `strip_auto_generated_spec_blocks` and CI `material-specs.sh` exclude this generated block from `#1183` material-rewrite detection.
- **Sharded source-CI catalog & dual-root readiness (`assets/tools/source_ci_profile.rs`, `assets/tools/source_ci_workflow_owned.rs`, `src/decapod/core/readiness_profile.rs`, `src/decapod/core/validation_runtime/snapshot/source_import.rs`)**: Adds `pre-build-validate`, splits `selective-core` into `selective-core-1..3` + `selective-core-status` (`Tests (core)`), splits `selective-cli` into `selective-cli-1..3` + `selective-cli-status` (`Tests (cli)`), retains `selective-core-*` and `supabase-consumer` on release-only cuts (`#1879`), updates `reviewed_workflow_digests()`, and maps all new job names in `source_import::job_name` and `readiness_profile::matrix`.
- **Separate offline fixtures and Rust library custody** (#2084). `source_ci_profile.rs` defines two finite recipes for the exact next-hop CI workflow. The offline job owns the targeted recovery fixture and the eight Cloud boundary targets. A distinct test job owns the unfiltered feature-enabled library suite, and the Core aggregate depends on its successful result. `readiness_profile.rs` admits the separate graph only for the independently reviewed workflow digest. The current carrier uses the existing combined recipe during controller rollout. `tests/fixtures/consumer_library_workflow.patch` records the exact carrier for independent rollout verification.
- **Governed docs sync & Nix release tag gating (`assets/tools/docs_autosync_governed.sh`, `.github/workflows/docs_autosync.yml`, `.github/workflows/nix-flake.yml`)**: Encapsulates scheduled docs sync in a testable script enforcing `begin-pr` -> `docs build` -> `trajectory` -> `specs.refresh` -> `checkpoint` -> `verify-checkpoints --publication-material` -> non-force push (`#1388`), and extends `nix-flake.yml` to accept native SemVer `refs/tags/v*` release pushes alongside squash/linear and merge-commit `master` pushes (`#1626`).
- **ETag conditional polling (`src/decapod/core/snapshot_provider/mod.rs`, `src/decapod/core/snapshot_provider/github_quota.rs`)**: `PublicGithubReads` maintains a bounded 64-entry in-process ETag validator cache (`If-None-Match`), handling HTTP 304 Not Modified without charging rate-limit request counts (`observe_not_modified`) while failing closed on unexpected 304s or malformed ETag headers (`#1573`).

## Hardening & Assurance Architecture Additions (#1934, #1935, #1936, #1964)

- **Atomic LCM index rebuild (`src/decapod/plugins/lcm.rs`)**: `rebuild_index` validates all ledger event content hashes prior to opening a single `BEGIN IMMEDIATE ... COMMIT` transaction over `originals_index`, preserving the existing derived index on `status = "failed"` rather than deleting prior rows before per-event inserts; `rebuild_index_from_ledger` executes inside a single `BEGIN IMMEDIATE ... COMMIT` transaction with explicit `ROLLBACK` (`tests/derived_replay_1936.rs`, `docs/derived-data-and-replay.md`).
- **Crash-recovery & schedule-fencing verification (`tests/crash_durability_1934.rs`, `tests/lease_fencing_consistency_1935.rs`)**: Exercises subprocess `SIGKILL` during `workspace_lifecycle::reserve` between `Receipt` append and directory publication (verifying exact staging recovery without clobbering peer worktrees), CLI `govern workunit journal-status`/`recover` idempotency inside todo-scoped worktrees, and a deterministic 3-agent + clock-skew state-machine model checker enforcing monotonic `lease_generation` and `task_journal_verify` parity (`docs/durability-and-fencing.md`).
- **Strict container-signer origin boundary (`src/decapod/core/container_signer.rs`)**: `ContainerSignerPolicy::sign_request` validates `req.url` via `extract_origin_relative_path` (exact case-insensitive `scheme://authority` match, no `@` userinfo, no `#` fragment, leading `/` path) and exact `is_container_allowed_cloud_operation` route matching rather than `starts_with` / `ends_with` substrings.

## Whole-Source Egress & Revocation Gate (#1944)

- **Model asset URL validation (`src/decapod/core/model_assets.rs`)**: `download_public_asset` enforces `crate::core::trust_egress::validate_egress_url(url, &[])` in addition to the `https://` scheme guard before allocating private cache destinations or spawning `/usr/bin/curl`.
- **Recursive `src/decapod/` egress/host scanner (`tests/trust_egress_gate.rs`)**: `whole_src_outbound_network_and_telemetry_sinks_are_inventoried_and_fail_closed` strips `#[cfg(test)]` blocks and comments across `src/decapod/**/*.rs`, verifying every outbound sink matches `REVIEWED_OUTBOUND_SOURCE_SINKS` + `docs/trust-and-egress-inventory.md`, every production `https://` host passes `validate_egress_url` or `NON_EGRESS_INFORMATIONAL_HOSTS`, and `TelemetryRetentionPolicy::default().allow_identifier_observation` remains `false`.

## Validation Custody, Sidecar History, Maintainer Signer, and Dual-Root Hardening (#2866-#2871, #2874, #2875, #2882)

- **Zero-CLI pre-PR GitHub Issue approval carrier & PKCS#8 v1 loader (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/plugins/policy.rs`, `src/decapod/core/repository_profile.rs`, `#2882`, `#2867`)**:
  - `verify_github_issue_comment_payload` and `verify_github_issue_comment` verify an open non-PR GitHub Issue belonging to the canonical `origin` repository, scan chronological issue comments tracking each non-bot, non-agent human commenter's latest decisive intent (`classify_github_issue_comment_intent`: exact 64-hex `transition_id` + standalone `approve`/`approved` without negation/revocation; later `revoke`/`reject`/`deny`/`cancel`/`not approved` supersedes prior approval), verify live repository collaborator permission (`ADMIN`/`MAINTAIN`/`WRITE`, matching user ID) via `gh_api_json`, bind a canonical `decapod.github-issue-transition-approval.v1` SHA-256 digest into `VerifiedReceiptDetails` / `ConsumedTransitionReceipt` (`authority_basis = "github_issue_comment"`, `github_issue_number`, `github_comment_id`), and re-verify live comment + digest + candidate blob SHA-256 inside `resolve_dual_root_contract_transitions`.
  - `load_ed25519_pkcs8_keypair` in `sign_contract_transition_envelope` attempts strict `Ed25519KeyPair::from_pkcs8` (PKCS#8 v2) first and falls back to `Ed25519KeyPair::from_pkcs8_maybe_unchecked` exclusively for standard 48-byte RFC 5208 / RFC 8410 PKCS#8 v1 Ed25519 DER envelopes before validating the derived public key against enrolled trusted `signers.keys` (keeping corrupted v2 envelopes rejected).

- **Sidecar verification stream reads (`src/decapod/core/validation_history.rs`)**: `lookup_for_target` and `lookup_current_workunit` branch on `history_uses_sidecar(store, root)?`, reading `SidecarStateRepo::list_validation_history_events()?` (`refs/decapod/governance/verification`), validating each `CompletionRecord` via `decode_sidecar_completion_record`, filtering revoked/superseded records via `check_sidecar_disposition`, enforcing `todo::check_validation_binding_state` custody parity, and rejecting target-only records in full workunit lookup (`#2868`).
- **Fail-fast disk headroom gate (`src/decapod/core/workspace_capacity.rs`, `src/decapod/core/workspace.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**: `evaluate_validate_disk_headroom` and `require_validate_disk_headroom` compute the required floor as committed base reserve (`32 GiB` default or committed `min_free_bytes`, honoring explicit `0` opt-out) plus optional committed `workspace.validate_headroom_bytes`, executing inside `verify_fast_structural_readiness_prerequisites` so `WORKSPACE_DISK_SPACE_LOW` aborts in sub-second startup preflight with `decapod workspace prune-merged` hints (`#2869`).
- **Go whole-package Pass 1 dual-root exclusion (`src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/core/native_proof/snapshot.rs`)**: `collect_candidate_only_go_test_paths` identifies `*_test.go` files present at candidate HEAD and absent at `accepted_base_sha` whenever Pass 1 runs Go test commands or overlays `*_test.go` verifiers; `overlay_accepted_base_verifiers` re-verifies absence at `accepted_base_sha` via `git ls-tree` before removing them from the Pass 1 snapshot and logs `excluded_candidate_only_paths` in `dual-root-base-<N>.diagnostic.json` (`#2871`).
- **Maintainer signer enrollment & WebAuthn-safe parsing (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/plugins/policy.rs`, `src/decapod/lib.rs`)**: `Signers` accepts optional `webauthn_keys` alongside `keys` under `deny_unknown_fields`, raises the trusted signer file cap to 32 KiB, adds `init_maintainer_ed25519_signer` / `inspect_maintainer_signers_status` (pre-bootstrap, session-free, rejecting `DECAPOD_AGENT_ID` and in-repo key paths), and broadens `is_disallowed_agent_principal_handle` to catch agent suffixes (`-agent`, `_agent`, `-bot`, `_bot`) and tool prefixes (`agy-`, `claude-`, `codex-`, `llm-`, `assistant-`) (`#2867`).
- **Per-job mixed-attempt GitHub Actions custody & advisory classification (`src/decapod/core/snapshot_provider/{github_artifacts,provider,read_authorization,automatic}.rs`, `src/decapod/core/validation_runtime/snapshot/source_import.rs`, `src/decapod/core/proof.rs`)**: `GithubArtifactSelection.job_run_attempt` and `download_artifacts_batch_for_attempts` bind each job's archive origin `/runs/{run_id}/attempts/{job_attempt}/artifacts/{artifact_id}` and `ProducerContext.run_attempt` to `job.run_attempt()` (`1..=run.run_attempt`) on the exact `(run_id, head_sha)`; `AuthorizedGithubWorkflowRerun::new_failed_jobs` seals `POST .../rerun-failed-jobs`; and `classify_github_workflow_failure_with_policy` separates accepted-base `[proof].advisory_ci_jobs` from required catalog jobs (`#2870`).
- **Non-interactive sidecar Git subprocess wrappers (`src/decapod/core/sidecar_state.rs`)**: Local wrappers around `memoria_core::git_transport::git_in_dir_with_env` enforce `NONINTERACTIVE_GIT_ENV` (`GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`) on every `git_in_dir`, `partial_clone_blobless`, `fetch_targeted_refs`, `atomic_push_refs_cas`, and `push_writer_ref_with_retry` invocation without mutating process-global environment variables (`#2874`).
- **Shared `todo_state` Memoria Cloud vs local sidecar backend labeling (`src/decapod/core/todo_state.rs`, `src/decapod/core/docs_cli.rs`)**: Because `#2725` unified `[repo].backend = "darkmatter"` (CLI alias `--backend cloud`) onto `SidecarStateRepo::open_cloud_memoria` -> `MemoriaCloudDriver` -> `/functions/v1/decapod-onboarding/cloud-control` (`memoria_write` / `memoria_read`), `run_todo_cli_in_workspace` dispatches both local Git sidecar and Memoria Cloud through `todo_state::run_state_todo_command`. Helper `todo_state::todo_backend_label(sidecar)` derives `"darkmatter"` when `sidecar.is_cloud_memoria()` is true and `"state"` otherwise across all 36 JSON response envelopes, eliminating the hardcoded `"backend": "state"` misrepresentation while keeping loopback `DECAPOD_CLOUD_TEST_ORIGIN` routing (`DECAPOD_TEST_MODE=1`) and zero local Git/SQLite fallback intact (`#2875`).

## Native cloud history (#2872)

New cloud histories use Git commits, trees and blobs through the locked Memoria core. The storage backend holds unattached objects before an atomic ref update. Only the raw segments required for direct indexed reads accompany their lookup rows. Existing JSON manifest histories follow their original parent chain. No background conversion or local checkout is required. Manifest and active frontier initialization can only create absent refs. On a conflicting create or an uncertain protocol reply, opening a repository may use a stable, independently re-read peer state with matching schema and repository identity. It cannot credit that write to the opener or overwrite the peer’s work.

<!-- decapod:capability-overlay:persistent-state:start -->

Generated capability obligations: `persistent-state` is declared for this project. These are decisions and proof requirements, not claims of implemented behavior. Resolve each against project source and tests; record unsupported or non-applicable mechanisms explicitly.

## Persistent State Architecture Overlay

### State Ownership
- Each entity type MUST have a designated state owner
- State ownership boundaries MUST be explicitly documented
- Cross-boundary state access MUST go through defined interfaces

### Transaction Boundaries
- Multi-entity mutation atomicity and partial-failure treatment MUST be documented and proven for the selected store
- Transaction boundaries MUST be documented in ARCHITECTURE.md
- Document compensation or other partial-failure treatment if distributed operations exist

### Storage Abstraction
- Storage ownership, consistency behavior, and access boundaries MUST be explicit
- Portability or swappable implementations are project decisions, not universal requirements
- Migration and rollback treatment MUST match the selected storage technology
<!-- decapod:capability-overlay:persistent-state:end -->

<!-- decapod:codebase-contract:start -->
## Codebase Contract Snapshot

- Core modules (250): `action_admission`, `admission_receipt`, `agent_eval`, `agent_interop`, `analyze`, `anneal_pilot`, `ansi`, `artifact_clarity`, `assets`, `assurance`, `atomic`, `auth`, `authoring`, `backend`, `bounded_process`, `branch_readiness_proof`, (+234 more)
- Plugin/extension modules (9): `container`, `doctor`, `federation`, `federation_ext`, `health`, `knowledge`, `memoria_bridge`, `policy`, `verify`
- Build manifests (10): `BUILD.bazel`, `Cargo.toml`, `assets/tools/laya-native/Cargo.toml`, `bindings/typescript/native/Cargo.toml`, `bindings/typescript/package.json`, `flake.nix`, `packages/pi-decapod/package.json`, `tests/fixtures/activation_conformance/greeting/Cargo.toml`, (+2 more)
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->
## Codebase Attestation

- Repository signal fingerprint: `bc97c9212ee81dfae5fc0bde8bf9a8647cef82d1b1bb2384c9a96115936f71c3`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (14 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (44 files), `bindings/` (9 files), `docs/` (4 files), `examples/` (1 files), `packages/` (4 files), `src/` (389 files), `tests/` (409 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->

## Outcome-Implied Responsibilities, Coverage Gate & Delivery Progression (`#1981`, `#1982`, `#1983`, `#1367`)

- **Core derivation & progression engine (`src/decapod/core/professional_defaults.rs`)**:
  - `compose_governing_request`, `classify_task_profile`, `resolve_delivery_endpoint`, `derive_professional_contract`, `summarize_duties`, `refine_duty_disposition`, `evaluate_duty_coverage`, and `advance_delivery_progression` share one pure-Rust contract across orientation, plan governance, validation, and workunit continuation, delegating direct main-merge freshness checks to `evaluate_main_merge_authorization` (`src/decapod/core/obligation_ledger.rs`).
- **Plan governance, worktree policy & workunit continuity (`src/decapod/plan_governance.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`, `src/decapod/core/workunit.rs`)**:
  - `GovernedPlan` retains original intent, duties, delivery endpoint and phase across reconciliation. `resolve_delivery_policy_from_repo` hashes the exact accepted bytes returned by `db_maintenance::resolve_repository_policy` and derives the PR workflow from accepted configuration or committed workflows. The planner separates human review policy from required forge approvals and direct merge grants (#2783).
  - `validate_plan_progress_at_root` enforces `evaluate_duty_coverage` against current `HEAD`, accepted target commit, and accepted `.decapod/config.toml` SHA-256 digest before admitting `PlanState::Done`; `workunit_journal_status` projects the task's `derived_duties`, `duty_summary`, `delivery_endpoint`, and `delivery_phase` for cold resume (`#1367`).
- **CLI, RPC & doc surfaces (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/rpc.rs`, `docs/agent/{config-schema,repository-readiness}.md`)**:
  - `run_infer_orientation` and `governed_plan_context` populate `OrientationPacket` and `GovernedPlanContext` (`context.resolve`) without truncating `>5` derived duties; `PlanCommand` exposes `--original-request`, `--clarification`, `--affected-path`, `--derive-duties`, `derive-duties`, `refine-duty`, `verify-coverage`, and `advance-delivery`.

## Compound Refusal Recovery Solver (`#2011`)

`src/decapod/core/recovery_plan.rs` implements a pure, deterministic solver (`solve_minimal_recovery_plan`) over canonical `BlockingPredicate`, `RecoveryCandidateOp`, and `RecoveryBinding` inputs:

- **Candidate admission & safety filtering**: Excludes `RequiresHumanAuthority`, `HumanAuthorityGrant`, `Denied`, `Unsupported`, and revision-mismatched `Stale` candidates from autonomous sets, recording each honestly in `rejected_or_unsupported_alternatives`. Blocks write/retry ops (`is_retry_or_write`) from clearing `UnknownAfterSend` predicates.
- **Prerequisite closure & topological ordering**: Enforces explicit `prerequisite_ops`, `requires_predicates_cleared`, predicate `depends_on` ordering (requiring active prerequisite blockers to be cleared), and strict precedence of `reconciles_uncertain_effect` readback ops ahead of every `is_retry_or_write` op via deterministic Kahn's topological sort.
- **Lexicographic preference without fake scalar optimality**: Compares valid covers strictly by `(max_authority_expansion, authority_expanded_op_count, max_scope_breadth, max_side_effect_class, total_side_effect_rank, op_count, canonical_op_ids)`. Candidate sets `<= EXHAUSTIVE_CANDIDATE_LIMIT` (`12`) use exact exhaustive subset search (`SearchOptimality::ExactExhaustive`); larger vocabularies use a deterministic bounded conservative solver (`SearchOptimality::BoundedConservative`) that explicitly disclaims global optimality.
- **Independent verification & adapters**: `verify_recovery_plan` independently checks authority non-escalation, completeness, prerequisite ordering, stale rejection, uncertain-effect readback precedence, and overbroad authority selection. Adapters (`build_recovery_input_from_symptoms`, `derive_recovery_plan_from_grant`, `derive_recovery_plan_from_obligation_ledger`) connect `core/rpc.rs`, `core/effective_grant.rs`, and `core/obligation_ledger.rs`.

## Bounded Executable Counterexample Architecture (#2010)

- **Producer/consumer contract (`src/decapod/core/counterexample.rs`)**: Encodes `CounterexampleArtifact` (`schema_version = "1.0.0"`, `#[serde(deny_unknown_fields)]`) binding `RequirementBinding`, `SubjectBinding`, `CandidateBinding`, `PolicyBinding`, `RunnerEnvironment` (`ExecutorTrustClass` + `ContainmentMeasurement`), `BoundedCounterexampleInput`, `OracleSource`, `base_execution`/`candidate_execution`, `TimingRecord`, canonical `artifact_digest`, and domain-separated `ring::signature::ED25519` `RunnerSignature`.
- **Independent classification & containment seam (`src/decapod/core/counterexample.rs`, `src/decapod/core/validation_runtime.rs`)**: `evaluate_counterexample` and `independent_consume_counterexample_json` independently derive `CounterexampleResultClass` without trusting producer claims; `run_bounded_counterexample_command` reuses `BoundedCommand::bounded_capture` only when `evaluate_containment_support` proves measured independent isolation (reporting `unsupported/not_run` for `PosixLimitsOnly`/`UncontainedHostProcess`); `run_bounded_differential_fuzz` performs seeded bounded shrinking against finite sound reference oracles; `ValidationReport::apply_counterexample_evaluations` attaches bounded `DeveloperFinding`s, offline SARIF `2.1.0` (`to_sarif_log`), and typed blockers only under `PolicyEnforcementMode::RequiredByAcceptedPolicy` while preserving existing `stage_dispositions`.

## Shared Cloud Context, Claim Preflight, Delivery Readback & CI Pacing (`#1990`, `#1991`, `#1993`, `#1996`, `#1998`, `#2001`)

- **Shared Cloud operational context & Local SQLite isolation (`src/decapod/core/cloud_context.rs`, `src/decapod/plugins/knowledge.rs`, `src/decapod/core/cloud_parity_matrix.rs`)**: `plugins::knowledge::resolve_context` resolves the effective repository and worktree backend via `cloud_workspace::is_cloud_project` before touching any local SQLite store path. In Cloud mode it queries `core::cloud_context::resolve` over Dactyl (`repository_context_v1`), combining current guidance, decision revisions, requested task revision, and todo event watermark in one hosted read while returning `cloud_knowledge_unavailable` (with typed `cloud_unavailable_reason`) on unavailability without opening or mutating retained `.decapod/data/decapod.db`.
- **Cloud claim preflight (`src/decapod/core/todo.rs`)**: `check_cloud_todo_preflight` admits exclusive hosted claims with optional bounded lease duration (`60..=86400`s) while rejecting shared claims (`CLOUD_CLAIM_MODE_UNSUPPORTED`), out-of-bounds lease TTLs (`CLOUD_LEASE_TTL_INVALID`), and explicit `--intent-anchor` (`CLOUD_CLAIM_INTENT_ANCHOR_UNSUPPORTED`) before connector dispatch.
- **Post-PR delivery readback (`src/decapod/core/workspace_publication.rs`, `src/decapod/core/workspace_diagnostic.rs`)**: `diagnostic_read_pr` reconciles the requested PR using two GitHub snapshots bracketing required-check reads and maps `target_pr.merge_observation` and `matches_workspace_candidate` against the exact checked-out head and configured target branch.
- **Whole-run host measurements & reduced GitHub polling (`src/decapod/core/flight_recorder/outcomes.rs`, `src/decapod/core/snapshot_provider/automatic.rs`, `src/decapod/core/snapshot_provider/github_quota.rs`)**: Flight recorder comparison adds opt-in per-run stage clocks and volume metrics (`decapod.outcome-measurements.v1`) with explicit missing reasons; `OfficialCli` adds ETag/304 conditional request caching and quota pacing; in-process `PollState` caches terminal successful GitHub workflow attempts to skip repeat intermediate polls while performing a fresh recheck of all required workflows at the final barrier.
- **Pinned release installers & Hop 2B selective custody (`assets/tools/integration_shards.rs`, `assets/tools/source_ci/selective-{prepare,worker}.sh`, `src/decapod/core/readiness_profile.rs`)**: Pins `cargo-dist` release tarballs in `.github/workflows/release.yml`, stages compile-once selective targets with archive custody digests (`selective-archive.v1`), and updates `[proof.required_profile].reviewed_sources_digest`.

## Wave 2 Hardening, Compositional Authority, Confinement & Outcome Handoff (`#1886`, `#2010`, `#2011`, `#875`, `#1367`, `#1981`, `#1982`, `#1983`, `#1935`, `#1936`, `#1630`, `#1944`, `#1964`, `#1989`)

- **MCP version selection (#2074).** The stdio initializer selects its response and session version from the implemented version list. For an unsupported offer it uses the newest entry in that list. The pinned Grok Build client can then discover tools using the selected revision.

- **Cloud workspace publish & counterexample RPC (`src/decapod/lib.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/rpc.rs`)**: Admits `WorkspaceCommand::Publish`, `workspace.publish`, and read-only `counterexample.evaluate` under Cloud backend routing while binding Cloud shared-resource exclusion to the active worktree checkout.
- **Draft publication feedback (`src/decapod/core/workspace_publication.rs`, `src/decapod/core/workspace.rs`)**: The publisher reuses the final verified GitHub PR readback to report draft status without another provider call. The final local and remote admission checks still precede the result.
- **Closed-unmerged PR progression & outcome handoff (`src/decapod/core/professional_defaults.rs`, `src/decapod/plan_governance.rs`)**: Adds `DeliveryPhaseStatus::ClosedUnmerged` (`PR_CLOSED_UNMERGED`) and canonical `OutcomeHandoffSummary` (`decapod.outcome-handoff.v1`) with secret redaction, 280-char text bounds, preserved historical evidence hashes, and read-only `decapod govern plan delivery-handoff`.
- **Compositional authority & incremental compaction replay (`src/decapod/core/compositional_authority.rs`)**: Recomputes effective scope as the strict intersection of actor grant, parent delegation, task policy, workspace custody, live lease generation, tool capability, and repo/tenant scope, and proves keyset-windowed incremental projections match full rebuilds across mid-read compaction and provider event drift.
- **6-layer confinement assurance & retrieval attribution (`src/decapod/core/confinement_assurance.rs`, `src/decapod/core/retrieval_attribution.rs`)**: Separates descriptor validation, executable bytes, actual launch, effective runtime sandbox, separately observed action, and independently validated result; distinguishes `Returned`, `ObservablyConsumed`, `CallerRatedHelpful`, and `ObservedRequirementResolution` alongside 4-arm host-compaction comparison with explicit `unknown` token telemetry.

## Claim Epistemics, Causal Attribution, Question Continuity & Held-Out Counterexample Benchmark (`#2023`, `#2024`, `#2025`, `#2010`)

- **Claim-level epistemic status (`src/decapod/core/epistemic_claims.rs`)**: `KnowledgeStatus` separates `Observed`, `IndependentlyVerified`, `InferredHypothesized`, `ReportedByOtherActor`, `UnknownUnavailable`, and `Refuted`. Each `SupportReceipt` binds receipt ID, source authority, subject, `EvidenceScope`, observation and freshness window, and a SHA-256 digest. `evidence_scope_supports_claim_scope` keeps general platform policy from diagnosing a specific case and keeps a visible artifact label from implying account-wide state. `EpistemicClaimLedger::record_or_promote_claim` promotes a hypothesis only on new, fresh, subject-matched, scope-sufficient evidence; repetition, consensus, and self-citation never upgrade a claim.
- **Causal attribution (`src/decapod/core/causal_attribution.rs`)**: `evaluate_causal_attribution` checks temporal feasibility (a later cause cannot explain an earlier effect without an independently verified, case-specific retroactive warrant), cause and effect scope (`OriginalPost`, `FollowUp`, `Thread`, `AccountWide`), and distribution metric separation (search discoverability, recommendation eligibility, timeline delivery, engagement). General rules and aggregate statistics stay background warrant only. `CausalAttributionLedger` keeps competing explanations, decisive missing observations, honest `CauseUnknown`, and dated counterevidence retractions in the canonical `events` journal (`causal.attribution.evaluated`, `causal.attribution.retracted`) without reverting to a superseded cause.
- **Governing question continuity (`src/decapod/core/question_continuity.rs`)**: `GoverningThreadState` holds the authorized objective, open questions, confirmed observations, known unknowns, commitments, rebuttals, and evidence gaps within `MAX_BOUNDED_RECORDS` (64). Response classification (`Answer`, `Hypothesis`, `GeneralBackground`, `Workaround`, `Refusal`, `CapabilityLimit`) feeds detectors for repeated refuted claims, template loops, topic drift, duplicate re-offers of completed actions, and published-versus-measured benefit conflation. `carry_forward` preserves state across context compression, tool handoff, and restart while keeping unverified narrative notes in `UnknownReason::UnverifiedHistory`.
- **Held-out counterexample benchmark (`src/decapod/core/counterexample.rs`)**: `evaluate_held_out_counterexample_benchmark` (`decapod.counterexample-benchmark.v1`) compares paired held-out tasks with and without bounded counterexample production, counts failed and cancelled runs in every denominator, and admits the optional producer only when net quality gain clears `ProducerActivationBudget` limits on latency, model calls, tokens, repair cost, and false positives.

- Core modules (151): `agent_eval`, `agent_interop`, `analyze`, `ansi`, `artifact_clarity`, `assets`, `assurance`, `atomic`, `auth`, `authoring`, `backend`, `bounded_process`, `broker`, `capabilities`, `capability_contract`, `capsule_policy`, (+135 more)

## Interactive Cloud Onboarding, Cross-Repo Session Reuse & Baseline Validation (`propodus#300`, `#301`, `#303`, `#304`)

- **Interactive Cloud init & sign-in walkthrough (`src/decapod/lib.rs`, `src/decapod/onboarding.rs`)**: `enrich_repo_context_interactive` surfaces `Decapod Cloud` directly alongside `Recommended` and `Customize`. In live interactive TTY sessions (`is_interactive == true`), `bootstrap_cloud_session_interactive` prints a clean sign-in card, opens the default browser (respecting `DECAPOD_NO_BROWSER` and `DECAPOD_TEST_MODE`), polls `/status` every 2 seconds up to `DECAPOD_CLOUD_LOGIN_TIMEOUT_SECS` (default 300s), and continues cleanly into `onboarding::ready(...)` instead of aborting with raw agent JSON. Non-interactive and `--format json` invocations preserve the exact headless `OnboardingPending` contract.
- **Origin-scoped machine identity reuse & Cloud workspace blocker (`src/decapod/core/cloud_session.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/rpc.rs`)**: `SessionStore` persists an origin-scoped machine identity session (`origin-<sha256(origin)>/session.json`) in the private machine data directory so initializing a new repository reuses a valid human session for the same verified Cloud origin while keeping per-repository authorization strictly server-verified. `get_workspace_status` inspects local Cloud session readiness (`local_session_ready_for_workspace`) and emits `BlockerKind::CloudAuthRequired` (`cloud_auth_required`) when a Cloud-backed repo has no ready local session.
- **TUI signup route-around, README Markdown stripping & baseline pre-build pass (`src/decapod/core/project_specs.rs`, `src/decapod/core/pre_build_validate.rs`)**: Preserves `CLOUD_PRICING_URL` while adding `CLOUD_SIGNUP_URL` (`https://decapodlabs.ai/signup/`) for interactive TUI copy, removes the stale `experimental` tag from `setup_review_rows`, strips inline Markdown (`**`, `__`, `` ` ``, `[label](url)`, `*`) in `strip_inline_markdown` / `readme_project_summary`, and accepts a schema-valid initial baseline `.decapod/governance.json` (where `change` is `None`) in `pre_build_validate::evaluate`.
- Repository signal fingerprint: `generated`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (288 files), `tests/` (300 files)

## Cloud contributor admission and interactive login

The CLI uses contributor admission for the exact originating GitHub repository from a checkout with committed Cloud configuration. Explicit Cloud initialization sends the browser through administrator setup. Interactive login uses the same admission path at sign-in start and during polling.

## Task-bound orientation after interruption (#1367)

`run_infer_orientation` selects the recorded original before composing the
governing request when a single-task plan is approved, executing, or done,
the current instruction readiness passes, and the recorded original agrees
with the unamended lineage at its reported instruction revision. The existing
professional duty and delivery endpoint derivation consumes that composition.

## Bounded GitHub artifact transport recovery (#2076)

The GitHub ZIP collector retries the same authorized request once after a
typed timeout or connection interruption. The retry shares the original
provider deadline. The existing source importer verifies the artifact
identity, byte count, digest and current workflow attempt.

## Managed branch task binding (#2075)

`workspace::extract_task_ids_from_branch` recognizes a leading generated task
ID in a managed topic. The parser keeps subsequent explicit underscore IDs and
generated IDs visible to existing custody checks. Legacy branch parsing still
uses the existing extraction rules.

## Local context temporal bounds (#2051)

The knowledge resolver reads effective bounds from scoped federation
records and converts them to whole epoch seconds with the current time
parser. The packet uses the earliest effective transition or existing
knowledge expiry. Future records remain excluded from the operative view
until their effective start.

## Task scope during an upstream merge

`collect_candidate_changed_files` reads the staged merge from Git. It checks prior committed changes from the common ancestor and uses the accepted target for the prospective index and working-tree differences.

## Atomic local task commitment

`core/todo.rs` writes the task creation event and its federation commitment through the same datastore connection and transaction. It refreshes the derived federation files after the canonical commit. The versioned recovery in `core/migration.rs` uses the original successful task creation event to materialize a missing commitment on older stores.

## Cloud resilience and bounded transport outcome wiring (#2163)

Decapod pins `dactyl-db = "=0.26.0"` (upgraded from `=0.25.0`) in `Cargo.toml` and wires its bounded
transport outcome primitives (`ServiceOutcomeClass`, `ReadRetryPolicy`,
`MAX_RETRY_AFTER_SECONDS`, `AccountOperation::is_safe_read_retry`, and
`CloudResponseMetadata`) across `src/decapod/core/error.rs`,
`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_admin.rs`,
`src/decapod/core/cloud_project.rs`, `src/decapod/core/cloud_proof.rs`,
`src/decapod/core/cloud_workspace.rs`, `src/decapod/core/dactyl.rs`,
`src/decapod/core/propodus.rs`, `src/decapod/core/cloud_todo_operation.rs`,
`src/decapod/core/rpc.rs`, and `src/decapod/lib.rs`:

- `cloud_client::cloud_read_retry_budget()` configures `ResourceBudget::v1()`
  with `ReadRetryPolicy::bounded()` for provably read-only Cloud operations on
  `CloudConnector`, `DactylBridge::from_storage_context`,
  `DactylProofControlTransport::read_control`, and `LiveHostCloudRelayExecutor`,
  while mutating operations keep automatic transport retries disabled.
- `cloud_client::transport_error_for_operation_with_metadata` and
  `cloud_client::admin_transport_error_with_metadata` evaluate
  `DactylError::operational_disposition_with_context` with captured
  `CloudResponseMetadata`, propagating `CloudFailureClass`, bounded
  `retry_after_seconds` (clamped to `1..=MAX_RETRY_AFTER_SECONDS`),
  `request_id`, `Decapod-Cloud-Status: maintenance` detection, and
  `readback_required` while keeping `CloudAuthDiagnostic` and
  `cloud_todo_operation::Diagnostic` compact under Clippy's `result_large_err`
  threshold.
- Pre-dispatch session refresh outages (`MutationOutcome::NotAttempted`)
  preserve the prior saved session phase in `cloud_client::acquire_for_journey`
  so valid sessions resume automatically on recovery, whereas post-dispatch
  failures on one-time auth exchanges and mutating operations fail closed
  without blind replay and never create `.decapod/data/decapod.db`.

## Harness-independent action admission, causal execution witnesses & effect reconciliation (#2031, #1964, #2032)

`src/decapod/core/action_admission.rs` implements Decapod's harness-independent pre-action admission decision point (`admit_action`, `admit_action_authoritative`), kernel-witnessed confined execution (`execute_admitted_action_confined`, `inspect_oci_container_boundary`, `require_causal_execution_witness`, `KernelExecutionWitness`), atomic single-winner post-action effect reconciliation (`reconcile_action_effect`, `reconcile_action_effect_authoritative`), independent kernel workspace/Git readback (`compute_kernel_workspace_effect_digest`), OCI boundary verification (`verify_oci_boundary_evidence`), durable worktree provenance flow taint (`DurableFlowTaintRecord`), bounded host enforcement conformance matrix (`default_host_enforcement_matrix`), and four-question composite epoch audit (`evaluate_four_question_audit`) without introducing a new crate, daemon, extra policy database, or generic tool runtime.

Authoritative admission derives `BoundaryPolicy` and live custody independently from existing Decapod primitives: canonical `project_root` via `workspace::get_workspace_status`, active local session tokens via `read_agent_session`, live exclusive task leases via `todo::capture_execution_custody` (`decapod.db::tasks`), and live expiring target-fingerprinted trusted operator approvals via `plugins::policy::list_approvals` and `plugins::policy::derive_fingerprint` (`decapod.db::approvals`). Durable single-use nonce replay protection, pre-action baseline target SHA-256 snapshots, persisted kernel admission records (`PersistedAdmissionRecord`), single-use execution claims, kernel-persisted causal execution witnesses (`KernelExecutionWitness`), worktree flow-taint metadata (`DurableFlowTaintRecord`), and single-use reconciliation markers are stored atomically in the existing `decapod.db::request_dedupe` table through `DbBroker::with_transaction`, surviving across separate daemonless CLI/RPC invocations and serializing concurrent reconciliation requests to exactly one winner. `execute_admitted_action_confined` binds execution to `compute_execution_spec_digest`, checks pre-launch baseline hashes against drift, scrubs inherited secrets via `confinement_assurance::scrub_inherited_environment`, launches real rootless OCI containers (`--network=none --cap-drop=ALL --security-opt=no-new-privileges --read-only --tmpfs /tmp:rw,noexec,nosuid` plus four admission labels including a CSPRNG `witness_nonce`, mounting `:ro` for `ReadOnly`) or atomic canonical workspace writes for `host_mediated_workspace_wrapper`, runs live `podman inspect` / `docker inspect` verification before cleanup, and records the tamper-evident `KernelExecutionWitness`. `reconcile_action_effect_authoritative` executes admission lookup, single-winner duplicate detection, live readback, mandatory `require_causal_execution_witness`, and receipt commit inside one atomic `DbBroker::with_transaction`, refusing `governed_ready = true` whenever a kernel-persisted witness is absent or mismatched even when a runtime is available, caller isolation JSON is well-formed, and workspace bytes changed on disk.

### Local session lease reconciliation

Local session cleanup updates the assignee, exclusive lease deadline, and lease lifecycle in the same task-journal transaction. Checkout-scoped expiry selects the bound task with the matching lease generation.

## Shared-substrate consultation in managed `AGENTS.md` (#2191)

`src/decapod/core/assets.rs::template_agents()` updates the canonical `AGENTS.md` universal contract template to explain why agents consult Decapod as a shared engineering substrate across orientation, initialization (`

## Mandatory Initialization: Join Your Peers`), pre-inference governance, invocation (`

## Decapod Invocation Contract`), living specs (`

## Living Specs & Governance: Preserve What You Learn`), epistemic custody, and trajectory (`

## Run-Level Trajectory and Proof: Preserve Your Reasoning`). Peer participation is scoped strictly to agents working under the managed contract (`Other agents working under this contract use Decapod.`), and persistence is scoped strictly to contributions recorded through Decapod (`Each invocation ends; contributions recorded through Decapod remain with the repository.`). All four bash command blocks, twelve Golden Rules, normative invariants, safety invariants, operating notes, and validator anchor blocks remain unchanged. `src/decapod/core/assets.rs::previous_prompt_safety_template()` matches `CURRENT_AGENTS_PROMPT_SAFETY_PARAGRAPH` for `AGENTS.md` alongside `CURRENT_PROMPT_SAFETY_PARAGRAPH` for harness entrypoints (`CLAUDE.md`, `GEMINI.md`, `CODEX.md`), preserving bounded prompt-safety migration compatibility and harness entrypoint parity (all three compact entrypoints stay at 70 lines and defer to `AGENTS.md`) without adding any subsystem, daemon, or policy relaxation.

## Externally provisioned workspace qualification (#2215)

- **Schema & custody bindings (`src/decapod/core/todo.rs`, `src/decapod/core/authoring.rs`)**: Extends `authoring_bindings` via idempotent `ALTER TABLE` migrations with `ownership_kind TEXT NOT NULL DEFAULT 'decapod_managed'` (`decapod_managed` | `externally_provisioned`) and optional non-authoritative `external_ref TEXT`. `admit_external_authoring` adopts an already-provisioned Git worktree only after verifying `observe_checkout` registration, canonical main-repository `.git` identity, non-main / non-protected branch status, absence of symlink aliases (`workspace::has_symlink_alias`), explicit non-`"unknown"` actor identity, active exclusive task lease ownership, execution authority, dependency readiness, and the one-task-one-live-worktree invariant (`AUTHORING_CHECKOUT_OCCUPIED` / `AUTHORING_TASK_ALREADY_BOUND`).
- **Unified admitted workspace predicate (`src/decapod/core/workspace.rs`, `src/decapod/lib.rs`, `src/decapod/core/validate.rs`, `src/decapod/core/effective_grant.rs`, `src/decapod/core/workspace_diagnostic.rs`)**: `workspace::is_admitted_isolated_workspace` admits either canonical `.decapod/workspaces/*` checkouts or worktrees with a verified `externally_provisioned` binding (`verified_external_authoring_binding`) whose live `repository_id` and `branch` still match. `check_authoring`, CLI/RPC worktree interlocks, `validate`, `find_active_task_for_checkout`, `workspace diagnose`, and `ensure_isolated_workspace_for_projection_mutation` all route through this predicate while keeping Decapod-managed `.decapod/workspaces/*` workflows unchanged and reconciling `#586`/`#587` Shadow Custody in `ensure_workspace`.
- **Ownership and retirement boundary (`src/decapod/core/workspace.rs`)**: `prune_workspaces_report_with_process_dir` never deletes, runs `git worktree remove` on, or discards uncommitted changes in any worktree bound as `externally_provisioned`, emitting `reason: "externally_owned"` in `skipped` even under `--force`. `detach_external_workspace` (`detach_external_authoring`) releases only the `authoring_bindings` custody record and preserves the external checkout, branch, and working tree intact.
- Local custody checks delegated authority before recording an external binding. The binding transaction refuses to write if the task journal changes during admission.

### Cloud account operation routing

The Cloud admin layer routes organization limits to the resource-limits operation and explicit project queries to account status. It normalizes direct and wrapped Cloud responses, and the organization readback preserves organization information when a billing probe requires account action.

## Preserve Local authoring custody during writer contention

Local startup consults an existing repository store through a read-only path. Private writes and schema repair still require their existing Local mutation paths and exclusive authoring custody.

## Expose bounded read-only claim health inspection

The Local health inspection uses the canonical Dactyl read snapshot and evaluates proof events without refreshing the advisory cache. The existing human-facing health getter remains available.

## Materiality-driven living specification obligations and scoped runbook retrieval (#2217)

- **Single authoritative materiality evaluator (`src/decapod/core/project_specs.rs::verify_spec_materiality_or_reviewed_attestation`, `verify_publication_spec_reviews`)**: Unifies living-spec materiality enforcement across all four gates (`src/decapod/core/pre_build_validate.rs`, `src/decapod/core/validate.rs`, `src/decapod/core/workspace.rs::ensure_material_specs_change_in_pr`, and `src/decapod/core/workspace_publication.rs::{verify_remote, verify_spec_reviews}`) plus `src/decapod/core/intent_reconcile.rs`. Routine changes without an authored spec prose diff are admitted solely when every required spec (`INTERFACES.md`, `ARCHITECTURE.md`, `SECURITY.md`, plus `OPERATIONS.md` whenever operational, workflow, deploy, infra, script, or config paths change) holds a fresh, substantive `unchanged-with-reason` `SpecReview` bound to exact current `spec_material_hash`, `repo_signal_fingerprint`, and `reviewed_diff_fingerprint` (`compute_diff_fingerprint`, hashing base commit OID, merge-base, canonical sorted non-governance changed paths, and base/head content digests).
- **Anti-falsification mechanical guards (`detect_materiality_contradictions`, `src/decapod/plan_governance.rs`)**: Fails closed with `SPEC_MATERIALITY_CONTRADICTION` whenever `unchanged-with-reason` is claimed without a resolved human `decision_ref` across contract-bearing `.decapod/config.toml` keys (`declared_capabilities`, `[proof]`, `[custody]`, `[governance]`, `[repo]` backend/isolation/architecture/product_type/base_branch), deployment/CI/container contracts (`.github/workflows/*`, `.buildkite/*`, `Dockerfile*`, `docker-compose*`, `compose*`, `deploy/*`, `infra/*`, `k8s/*`, `helm/*`, `terraform/*`, `*.tf`, `*.hcl`), or public CLI/RPC/schema surfaces (`schemas/*`, `*.schema.json`, `openapi*`, `*.proto`, `*.graphql`, `cli.rs`/`rpc.rs`/`RPC_OPS` public declarations). Preserves `FINGERPRINT_ONLY_SPECS` / `REMOTE_FINGERPRINT_ONLY_SPECS` for unreviewed or boilerplate-reason edits and `STALE_SPEC_REVIEW` on any post-review code edit or base advancement.
- **Scoped provenance-bound runbook & spec retrieval (`project_specs::parse_authored_spec_sections`, `load_authored_spec_sections_for_scope`, `src/decapod/core/docs.rs::resolve_authored_spec_scoped_context`, `src/decapod/core/context_capsule.rs`, `src/decapod/core/capsule_policy.rs`)**: Strips all auto-generated Decapod blocks via `material_spec_body()` before parsing `##`/`###` sections (respecting fenced code blocks so shell `#` comments stay intact), routes `operations`, `runbooks`, and `specs` capsule scopes directly to bounded authored sections clearly labeled `authored_repository_context` / `advisory` (never copied into `.decapod/OVERRIDE.md` or generated entrypoints), and preserves legacy `core|interfaces|plugins` resolution and canonical hash determinism untouched.

## Qualified native Rust library seam for agent-runtime integration (#2214)

- **Single authoritative kernel boundary (`src/decapod/core/library_seam.rs`, `src/decapod/lib.rs`)**: Qualifies Decapod's existing in-process Rust library crate as an additive, backward-compatible embedding seam layered strictly over existing `init`, `session`, `todo`, `workspace`, `context`, `interop`, and `validate` owners with zero second policy engine, zero background daemon, zero `std::process::exit`, zero `std::env::set_current_dir`, and zero process-global `SESSION_P_VAL` or environment variable leakage across concurrent callers.
- **Boundary hardening & failure semantics**:
  - `core::library_seam::run_library_boundary` wraps public library entrypoints with `std::panic::catch_unwind` so malformed or untrusted inputs return `LIBRARY_BOUNDARY_PANIC` rather than unwinding across embedded host boundaries.
  - `check_cancelled_pre_effect` (`CANCELLED_PRE_EFFECT`) and `check_cancelled_post_effect` (`CANCELLED_EFFECT_UNCERTAIN_RECONCILE_REQUIRED` for mutating ops) separate pre-effect cooperative cancellation from uncertain committed effects requiring authoritative state readback.
  - `run_validation_in_process_for_library`, `todo::complete_task_for_actor`, `verify::prepare_verified_completion_with_collector`, `validate::evaluate_mandates_for_agent`, and `run_current_workbranch_readiness_for_agent` allow in-process embedded hosts (`!allow_process_session_cache`) to execute Local validation, completion, and mandate checks without spawning `std::env::current_exe()` or reading `DECAPOD_AGENT_ID` from process environment.
  - `ensure_session_valid_in_dir` and `acquire_session_library` resolve Local caller sessions across linked worktrees via `find_governance_root(project_root)` fallback while keeping distinct repositories isolated, and `acquire_init_lock` serializes concurrent first-use `initialize_project_library` calls via an OS-temp advisory lockfile without polluting the repository tree.
- **Explicit non-goals**: In-process library embedding does not replace the standalone `decapod` CLI, does not weaken worktree/session/proof gates, never auto-enrolls Decapod Cloud (`allow_cloud_backend = false` default), and keeps CLI-only database maintenance (`data.database.*`, `data.compact`) and hosted Cloud admin RPCs (`cloud.*`) explicitly classified as unqualified (`LIBRARY_OP_UNQUALIFIED`).

## Keep Cloud security evidence separate from retained Local storage

The security admission checker resolves the checkout and accepted backend before reading action evidence. Local readiness uses its canonical Local store. A Cloud checkout reports unavailable hosted evidence through the current capability boundary.

## Release-bound semantic inventory of engineering state, relationships, and evolution (#2277 Phase 1)

- **Single reconciled logical inventory (`docs/datastore-v2/logical_contract_v1.json`)**: Pins `release = "0.181.5"`, `pinned_source_sha = "982019ab30202b84a76b7a8cd92150b912a445e5"`, `abi_version = "decapod.logical_storage_abi.v1"`, `storage_format_version = 2` (`min_reader_version = 0.144.2`, `min_writer_version = 0.144.2`), exact subsystem `schema_versions`, active SQLite write-boundary triggers (`trg_decapod_{tasks,task_verification,events}_{ins,upd}_contract`), and a canonical `inventory_digest` (`sha256:...`) verified against the live initialized SQLite catalog across all 36 active and lazy tables with zero new graph DB, zero new event store, and zero fifth invariant.
- **Reconciled runtime DDL drifts**: Aligns `authoring_bindings` (`ownership_kind TEXT NOT NULL DEFAULT 'decapod_managed'`, `external_ref TEXT`, unique index `idx_authoring_bindings_task_id`), `events` (retired v1 `idx_events_subject` replaced by `idx_events_stream_seq_unique` and partial composite `idx_events_stream_subject_seq` with `WHERE subject_kind IS NOT NULL AND subject_id IS NOT NULL`), `obligations` (`obligation_intent_ref_v1` on `(intent_ref, id)`), PK nullability metadata for rowid `request_dedupe.request_id` (`not_null: false`) vs `WITHOUT ROWID` `storage_migration_manifests.migration_id` (`not_null: true`), and removal of five retired redundant non-unique indexes dropped by `src/decapod/core/migration.rs::migrate_compact_redundant_relational_indexes`.
- **Typed directed multigraph & non-DB artifact boundary**: Describes per-table semantic entity descriptors (including explicit per-field authority overrides for mixed-semantics tables `meta`, `agents`, `tasks`, `task_verification`, `request_dedupe`, and `events`), typed directed multigraph relationships across five bases (`explicit_fk`, `validated_ref`, `recorded_assertion`, `advisory_link`, `witnessed_effect`) with cycles allowed and cross-namespace/cross-repo auto-linking forbidden, non-DB authoritative artifacts (`.decapod/governance.json`, `.decapod/config.toml`, `.decapod/managed/specs/*` + `.manifest.json`, `action_admission` durable receipts/witnesses/taints, read-only `observe.*` projections), and machine-private exclusions (`cloud-sessions`, `workspace-leases`, `CloudCustodyStore`). Remote PostgreSQL catalog qualification remains explicitly open (`local_runtime_catalog_verified_remote_postgres_catalog_pending`).

### Authoritative capacity inventory

The storage report and workstream admission use the lifecycle ledger.
A missing, uninitialized ledger represents an empty inventory. Unreadable
records, malformed events and unexpected filesystem types block storage
and workstream capacity calculations. Reconciliation preserves resources
until the authoritative inventory can be read.

## Deterministic, non-circular repository contract transition adjudication (#2294, #1949)

- **Elimination of ceremonial human-authorization gates:** Removed `src/decapod/core/local_approval.rs`, `PolicyCommand::Request` / `request_local_transition_approval_in_workspace` in `src/decapod/plugins/policy.rs`, and WebAuthn `v2` receipt verification in `src/decapod/core/repository_policy_approval.rs`. Updated `decapod.policy.accepted_repository_contract` (`src/decapod/core/validation_rules.rs`), `ValidationGuidance::for_repository_contract_repair` (`src/decapod/core/validation_runtime.rs`), `src/decapod/core/recovery_plan.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/projection.rs`, and `src/decapod/lib.rs` so contract and verifier failures direct autonomous agent repair (`human_authorization_required: false`, `autonomous_remediation_permitted: true`).
- **Layer A — Deterministic Monotonic Non-Weakening Adjudication (`src/decapod/core/repository_profile.rs::verify_accepted_transition_mode`, `preserve_accepted_monotonic`):** Verifies strict candidate self-consistency (`reviewed_sources_digest`, `reviewed_commands_digest`, `validate_contract`), immutable authority boundaries (`decapod.pr-readiness.v1` strict profile, `canonical_local_target`, `non_verification_paths`), target monotonicity (additive targets/commands/dependencies/shared inputs/platforms allowed; removals fail closed), command/execution monotonicity (`required = true`, identical `command`, `args`, `directory`, `environment`, `timeout_seconds >= accepted`, identical `program` and `toolchain_files` for every accepted platform; additive commands/platforms and legacy bootstrap allowed), and source-coverage monotonicity (existing `!ci_only` workflows cannot downgrade to `ci_only` or drop commands; newly discovered workflows may map locally or declare `ci_only = true` with a nonempty reason).
- **Layer B — Non-Circular Dual-Root Local Verification (`src/decapod/core/repository_profile.rs::collect_accepted_command_verifier_paths`, `compute_dual_root_verifier_changes`, `src/decapod/core/native_proof/snapshot.rs::overlay_accepted_base_verifiers`, `src/decapod/core/validation_runtime.rs::execute_dual_root_base_verifiers`):** Computes the accepted command verifier closure from direct `accepted_commands` references, invoked `package.json` `scripts`, and non-`ci_only` workflows, tracing static imports/sources only within `scripts/` and `assets/{scripts,tools,build}/`. When unchanged (`TransitionExecutionMode::BaseVerifierIntact`), the non-weakened candidate contract runs once on the frozen candidate snapshot. When changed (`TransitionExecutionMode::DualRootRequired`), Pass 1 overlays exact `accepted_base_sha` verifier bytes/modes (and accepted-base `package.json` `scripts` when an invoked script changed) onto a frozen candidate snapshot and runs all accepted commands (failing closed with `ACCEPTED_BASE_VERIFIER_FAILED` on any failure), followed by Pass 2 running all candidate commands on a fresh pure candidate snapshot.

- **Agent-owned proof repair without a write deadlock (#2594):** Three changes let an agent that `agent.init` assigns proof reconciliation actually finish it, or else stop with one precise, terminal decision request.
  - *Declaration order is authored intent.* `src/decapod/core/validate.rs` now rejects only empty or duplicate `[proof].commands` names. It no longer requires lexicographic order. Every consumer resolves commands by name, and `reviewed_commands_digest` already binds the declared order.
  - *Kernel-verified config reconciliation.* `src/decapod/core/repository_profile.rs::verify_non_weakening_proof_reconciliation_at_base` compares the proposed `.decapod/config.toml` with the accepted base copy. It requires every top-level table except `[proof]` (including `[security]`, `[custody]`, `[governance]` and RBAC) to be value-identical. Inside `[proof]`, only `commands`, `repository_contract` and `required_profile.reviewed_sources_digest` may change. The candidate must have a self-consistent `reviewed_commands_digest` and must pass `preserve_accepted_monotonic` (or `preserve_legacy_accepted_commands`), which also permits replacing an accepted command whose legacy runner is already absent at the accepted base with a real, non-trivial, required executable while retaining the command name, targets, and source coverage. `src/decapod/core/action_admission.rs::admit_action_authoritative_with_spec` runs this check only for in-process kernel callers (`execute_mediated_workspace_write`) that hold the exact `ConfinedExecutionSpec` whose digest the request binds. When the check passes, it lifts the default protected-path requirement for that single content digest. RPC `action.admit` callers supply only a digest and can never reach this path. Owners who list `.decapod/config.toml` in `[governance].protected_paths` keep the scoped-approval requirement. A refused reconciliation returns `PROOF_RECONCILIATION_NOT_KERNEL_ADMISSIBLE` with the exact reason. This approves nothing: `decapod validate` still recomputes the inventory and runs every required command.
  - *Missing legacy runner migration & reachable verifier replacement.* When an accepted command's verifier path is already absent as a git blob at `accepted_base_sha` (`missing_legacy_runner_commands`), `preserve_accepted_monotonic` allows replacing that absent runner with a real, non-trivial, `required = true` executable while retaining the command name, targets, timeout floor, and source coverage — removing the deadlock where a removed language runtime (such as Python) blocked convergence. Dropping coverage or substituting a trivial no-op (`true`, `echo`, `:`, `printf`) still fails closed. For any live accepted verifier or other non-monotonic transition, `verify_accepted_transition_mode` consumes its `approval` input via `independent_transition_approval`. That function accepts either an Ed25519 receipt re-verified against signers trusted at the accepted base (outside CI, the machine-local maintainer store is also trusted), or a consumed receipt from the policy datastore that is re-verified live and bound to the exact base, head, tree and transition ID. Plain local approval rows never count, and candidate-introduced signers are never trusted. Otherwise validation fails with `POLICY_TRANSITION_DECISION_REQUIRED` plus one `decapod.policy-transition-decision-request.v1` JSON object carrying the exact transition ID, base, head, source and command digests, reason, `inherited_missing_verifier_paths`, required authority, pre-PR carriers (`decapod govern policy consume --receipt`, `DECAPOD_REPO_TRANSITION_APPROVAL`) and resume semantics. Non-weakening transitions still need no human ceremony.

## Native snapshot references under concurrent work (#2325)

Native bundle preparation captures the reviewed HEAD, accepted target and tag inventory. The source and prepared snapshot prove the reviewed material and complete staged index. An unrelated worktree can advance a branch outside the bundle during preparation.

## Reflexive self-modification assurance & pre-change reference adjudication (#2043)

- **Core adjudication module (`src/decapod/core/reflexive_assurance.rs`, exported from `src/decapod/core/mod.rs`)**: Introduces `IndependentPreChangeReference`, `ReflexiveAdjudicationInput`, `ReflexiveAdjudicationVerdict`, `ReflexiveBlockerCode`, `classify_reflexive_surfaces`, `adjudicate_reflexive_change`, `AtomicPromotionState`, and `evaluate_reflexive_four_question_audit`. Candidate changes touching repository contracts (`.decapod/config.toml`, `.decapod/OVERRIDE.md`, `.decapod/policy/*`), evaluator/verifier code (`src/decapod/core/{validate,validation_runtime,validation_rules,repository_profile,repository_policy_approval,action_admission,governed_transition,readiness_profile,native_proof,proof,reflexive_assurance}.rs`, `src/decapod/plugins/{verify,policy}.rs`, `assets/tools/source_ci*`), or proof-harness/coverage files are classified against the accepted pre-change contract rather than candidate-authored exclusions.
- **Validation runtime & rule integration (`src/decapod/core/validation_runtime.rs`, `src/decapod/core/validation_rules.rs`, `src/decapod/plugins/verify.rs`)**: `validation_runtime::load_project` resolves `HEAD^{tree}`, `accepted_base_ref^{commit}`, and `{base}^{tree}` fail-closed with typed `REFLEXIVE_REFERENCE_MISSING` errors, invokes `reflexive_assurance::verify_workbranch_reflexive_reference`, reuses the already-loaded pre-change `accepted` configuration for `ci_attested::verify_policy_acceptance`, and preserves exact `REFLEXIVE_*` blocker codes alongside `ACCEPTED_BASE_VERIFIER_FAILED` in `ValidationReport::finish` and `verify.rs`. `validation_rules::evaluate_policy_transition_with_approval` fails closed with `REFLEXIVE_REFERENCE_MISSING` whenever a `repo.pr-readiness.v1` candidate lacks an independent base reference (both inside and outside CI) and rejects strict-to-local profile downgrades with `REFLEXIVE_VERIFIER_SELECTION_MANIPULATION`.
- **Atomic subsequent-candidate-only promotion**: `ReflexiveAdjudicationVerdict` always records `candidate_promoted_for_self = false`; `AtomicPromotionState::promote_accepted_candidate` advances the acceptance epoch strictly from `E` to `E + 1` only after independent post-acceptance observation (`IndependentAcceptanceWitness` with observer distinct from candidate author) on the exact adjudicated `(candidate_sha, tree_sha, base_sha)`, leaving prior authority untouched on any failure.

## Falsifiable Engineering Doctrine and Targeted Retrieval Fixtures (#2400)

- **Embedded constitution corpus & lookup routing (`assets/constitution.json`, `assets/build/compress_constitution.rs`, `assets/build/constitution_admission.rs`)**: Updates 11 existing nodes (`core/ENGINEERING_EXCELLENCE`, `core/METHODOLOGY`, `methodology/TESTING`, `methodology/QA`, `methodology/PRODUCT`, `methodology/ARCHITECTURE`, `methodology/KNOWLEDGE`, `methodology/MEMORY`, `methodology/METRICS`, `methodology/RELEASE_MANAGEMENT`, `methodology/RESEARCH_PRODUCTION`) and adds 15 bounded `lookup` keys (`<= 12` references per key, matching `assets/schemas/constitution.schema.json`) so `docs::resolve_scoped_context` and `decapod constitution search` surface relevant doctrine within `limit = 5` without modifying `BINDING_NODES`, `authority_review`, or `docs::resolve_mandates`.
- **Qualification suite (`tests/constitution_doctrine_2400.rs`)**: Executes `constitution_admission::validate`, verifies schema `lookup` item bounds, runs live `decapod constitution search --limit 5` and `decapod constitution get` against the compiled candidate binary across 5 scenario fixtures (`terse_feature`, `state_machine`, `ui_regression`, `interrupted_task`, `cross_module_change`), checks negative exclusion of unrelated nodes (`research/ALPHA_FOLD_2021`, `architecture/KUBERNETES`), and verifies explicit routing to `#2147`, `#2380-#2382`, `#2045`, `#2036`, `#2053`, `#880`, and `#2401`.

`core/laya_readiness.rs` runs only after required deterministic proof succeeds.
`core/readiness_assessment.rs` owns the bounded production projection and common
binding types; `core/laya_protocol.rs` defines the external worker protocol.
Disabled mode is the default. Advisory mode records missing-runtime and
budget-omission receipts before worker dispatch and leaves current proof
authoritative. A worker path triggers an independent source and accepted-target
recheck before publication. Required mode needs the reviewed manifest and a
private, verified runtime registration. Only a current affirmative decision can
permit the already-authorized publication step; abstention and rejection block.
No replay fixture or model response establishes build, custody or merge authority.

## Darkmatter repository backend (#2397)

The shared BackendType parser accepts darkmatter and the older cloud spelling for the same hosted route. Hosted workspaces continue through Dactyl without local fallback. Existing capability IDs, cloud RPC methods, device identities and project bindings stay stable.

## Controller prerequisite for scheduled docs recovery (#2073)

The readiness controller lists the exact prospective
`.github/workflows/docs_autosync.yml` digest. That workflow runs the report-only
path of `assets/tools/docs_autosync_governed.sh` with read-only contents and PR
permissions. The reporter measures docs from its accepted checkout, then
compares the generated patch with an open PR's exact base and head. Released
controller support must be available before the workflow activation.

## Review the release replacement workflow before activation (#2080)

The independent controller admits the exact prospective Constitution Sync
workflow for its existing path. The workflow fixture verifies the two
version-only release commits from accepted history and uses the ordinary
immutable context verifier for the new release's parent and checkout.

## Correction-Derived Team Conventions & Host-Parity Guidance (#2045)

- **Authority-tiered correction records on aptitude's shared `meta` store (`src/decapod/plugins/aptitude.rs`)**: Introduces `CorrectionAuthorityTier` (`EnforceablePolicy`, `AuthorizedConvention`, `CandidateLesson`, `OneOffTaskPreference`), `CorrectionLifecycleState` (`Active`, `Superseded`, `Revoked`), `CorrectionConventionRecord`, `record_correction_convention`, `get_correction_convention`, `record_agent_agreement`, `promote_correction_authority`, `revoke_correction_convention`, and `record_correction_outcome` persisted in the existing `meta` table under namespace `aptitude` (`correction_convention:<id>`) with zero new SQLite tables.
- **Non-promotion & verifier-custody invariants**: `OneOffTaskPreference` requires a concrete `task_id` and cannot inherit across repositories; `AuthorizedConvention` and `EnforceablePolicy` require explicit `approval_receipt_id` and `approver_actor`; repeated `record_agent_agreement` calls record telemetry only and never promote authority; unauthorized/agent callers cannot promote authority or modify a bound `verifier_ref` (`#2043`).
- **Deterministic host-parity resolution (`resolve_task_conventions_for_host`)**: Resolves matching guidance strictly from `(org_id, repo_id, task_id, target_paths, task_tags, budget_limit)` independent of `host_name` (Claude Code, Codex, and other hosts observe identical ranked results), enforces explicit same-org `cross_repo_inheritable` boundaries with repo-local override/revocation precedence, never silently omits `EnforceablePolicy` items under tight budgets (`mandatory_overflow`), surfaces contradictory active instructions explicitly (`conflict_resolution_required`, `conflicts`), retains negative false-applicability outcomes alongside recurrence avoidances, and guarantees `grants_execution_permission = false`.

## Precomputed `is_cloud_backend` Reuse Across Local Validation Gates (#2136, #1400)

- **Elimination of redundant per-gate backend probes (`src/decapod/core/validate.rs`)**: `validate_all` already computes `is_cloud_backend` once per invocation and passes it into each local SQLite-only validation gate. Thirteen gates previously still evaluated `|| DbBroker::new(&store.root).is_cloud()`, spawning `resolve_accepted_project_config` Git subprocesses repeatedly on every local `decapod govern project-check` / `decapod validate` call (~80 ms per gate). Reusing the precomputed `is_cloud_backend` boolean eliminates those redundant subprocess probes while preserving Cloud zero-SQLite isolation and resolving PR runner prerequisite smoke timeouts (`#2136`, `#1400`).

## Evidence-Backed Reusable Engineering Lessons & Verification Recipes (`src/decapod/plugins/knowledge.rs`, #2401)

- **Zero new memory stores or tables**: Stores structured compact `EngineeringLessonRecord` (`decapod.knowledge-lesson.v1`) payloads directly inside the existing `knowledge` SQLite table via `add_scoped_knowledge`, reusing existing entry IDs, scopes, `claim_id`, `merge_key`, `status`, `ttl_policy`, `expires_ts`, `supersedes_id`, `log_retrieval_feedback`, and `record_promotion_event`.
- **Provenance & authority separation**: `LessonProvenanceClass` keeps `ExternalReference`, `PriorTaskCorrection`, `MeasuredOutcome`, and `ApprovedPolicy` strictly distinct; `add_engineering_lesson` rejects secrets, raw transcripts, untrusted shell commands, wildcard generalizations (`*`/`all`), and >4 KiB payloads; `admit_lesson_promotion` refuses external-to-policy and recurrence-only promotions fail-closed.
- **Bounded retrieval with honest omissions & conflicts**: `resolve_applicable_lessons` enforces explicit `max_results` and `max_capsule_bytes` limits, explicitly reports expired/superseded/negative-scope/over-budget omissions in `excluded_or_omitted`, surfaces conflicting active resolutions on shared scopes in `conflicts`, aggregates prior `helped`/`neutral`/`hurt`/`unknown` feedback, and always sets `certifies_new_candidate = false`, `grants_execution_permission = false`, and `old_proof_applies_to_new_candidate = false`.

## Autonomous Progress vs Genuine External Prerequisites Without Approval Routing (#2054)

- **Five-way controlling progress classification (`src/decapod/core/observability_projections/supervisory.rs`)**: Adds `AutonomousProgressClass` (`AutonomouslyResolvableWork`, `IndependentProofPending`, `RejectedOrInvalidOperation`, `GenuineExternalPrerequisite`, `VerifiedCompletion`), `ExternalPrerequisiteBlocker`, `AutonomousProgressReport`, `classify_candidate_as_autonomous_or_external`, and `build_autonomous_progress_report`, attached via additive `#[serde(default)]` field `SupervisoryReentryProjection.autonomous_progress` and rendered in `render_supervisory_human`.
- **No mandatory in-scope human approval ceremonies (`#2294`/`#1949` 2026-12-10 correction)**: Sets `no_mandatory_in_scope_human_approvals = true`, routes policy-transition requests, ordinary proof recovery, agent uncertainty, and routine kernel admin noise back to autonomous or kernel-rejected buckets (`filtered_internal_approval_ceremony_count`), emits `ExternalPrerequisiteBlocker` entries (`is_internal_approval_ceremony = false`) strictly for genuine external prerequisites outside current repository/session authority (external credentials, OAuth, forge rulesets, cross-repo access), keeps pending proofs distinct from `verified_completion_count`, and separates optional human controls (`optional_observation`, `cancellation`, `new_intent`) from mandatory approval routing.

## Composed-Contract Seam Exploration in Tear Pilot (#2382 follow-up, coordinated with #2400 and #2147)

- **Custody + dedupe receipt seam (`src/decapod/core/tear_pilot.rs`)**: Adds `ComposedContractSpecification`, `TearAssuranceMethodKind` / `TearAssuranceMethodTaxonomy`, `TearSeamImplementation` (`FencedDecapodSeam` vs `BuggyUnfencedReceiptReplay`), `SeamOperation`, `SeamReplayToken` (`tpbt1_decapod_seam_`), `SeamCounterexample`, `ComposedSeamExplorationResult`, `run_composed_seam_exploration`, and `replay_composed_seam_token` over real Local SQLite custody (`tasks`, `task_owners`, `claim_task_with_lease`) and `request_dedupe` tables in disposable `TempDir` stores.
- **Compositional failure separation**: Standalone Component A (`INV-COMPONENT-A-SINGLE-OWNER-MONOTONIC-GEN`) and Component B (`INV-COMPONENT-B-RECEIPT-PAYLOAD-INTEGRITY`) checks are evaluated independently from the composed seam obligation (`INV-SEAM-RECEIPT-GENERATION-BOUND`), proving that component-level green checks do not imply seam-level safety across custody generation takeovers while preserving bounded-exploration honesty (`asserts_universal_production_correctness = false`, `grants_validation_readiness = false`).

## Bounded Source-Bound Architectural Micrographs & Cross-Agent Handoff Lineage (#2040)

- **Derived architectural micrographs (`src/decapod/core/context_capsule.rs`)**: Introduces `SubsystemMicrograph` (`decapod.context-micrograph.v1`), `MicrographSourceKind` (`DirectPrimarySource`, `AuthorizedDecision`, `AgentDeclaredExplanation`, `InferredRelationship`), `MicrographNodeStatus` (`Current`, `Superseded`, `Contradicted`, `Unverified`), `PrimarySourceLocator`, `PrimarySourceStatus` (`VerifiedCurrent`, `ChangedSinceCapture`, `Missing`, `Revoked`, `Redacted`, `Inaccessible`), `HandoffLineageEntry`, `build_subsystem_micrograph`, and `handoff_micrograph`.
- **Primary-source continuity & anti-laundering invariants**: Every micrograph declares `is_derived_projection = true` and `grants_execution_authority = false`, verifies primary-source locators against live checkout digests (refusing traversal `..` and redacting secret-sensitive paths), surfaces changed/missing/revoked/redacted/truncated items explicitly in `known_gaps`, downgrades unverified `DirectPrimarySource` nodes to `Unverified`, enforces hard node/edge/envelope budgets (`<= docs::MAX_CONTEXT_ENVELOPE_BYTES`), preserves bounded primary-source locators across `handoff_micrograph`, and increments `retelling_count` without ever elevating `AgentDeclaredExplanation` or `InferredRelationship` into authoritative proof.

## Material Delegated Decision Accounting & Handoff Lineage (`src/decapod/plugins/decide.rs`, #2053)

- **Zero new SQLite tables or stores**: Persists structured `MaterialDecisionAccount` (`decapod.material-decision.v1`) payloads directly inside the existing `decisions.rationale` column via `record_material_decision` -> `record_decision`, keeping routine edits in Git while accounting for consequential delegated choices.
- **Provenance, reversibility & proposal boundaries**: Enforces distinct `DecisionProvenanceClass` (`Observed | Inferred | Unknown`, refusing `unknown + verified=true`), requires non-empty `alternatives_considered` and `falsifier_or_evidence`, admits `BoundedReversibleAlternative` strictly when `within_accepted_scope && reversible_within_accepted_scope` (refusing out-of-scope or irreversible deviations fail-closed), and enforces `followups_are_proposals_only = true` (`followups_auto_authorized = false`).
- **Immutable handoff supersession**: `reconstruct_material_decision_lineage` links `supersedes_decision_id` within the same session (refusing cross-session supersession), separates active decisions from immutable superseded/abandoned history, surfaces unresolved assumptions, and carries proposal-only follow-ups across agent handoffs.

## Source-Led Provenance Architecture (`src/decapod/core/observability_projections/source_provenance.rs`, #2394)

- **Zero new stores or indexes**: Reuses existing read-only Git inspection (`run_git_readonly`, `run_git_stdout_trimmed`), historical `.decapod/governance.json` blob reads (`git show <commit>:.decapod/governance.json`), and read-only SQLite `decisions` queries (`open_sqlite_readonly`, skipped under Cloud backend to preserve zero-SQLite Cloud isolation) inside `capture_observation_with`.
- **Attribution & epistemic boundaries**: Walks `--no-renames` history strictly through `<commit>` (bounded by `max_commits_scanned <= 256`), reads governance metadata at each historical commit rather than live `HEAD`, keeps `author`, `committer`, `executor`, and `custody_holder` distinct, separates `Explicit` links from `Candidate` links, compares `<commit>:.decapod/config.toml` vs `HEAD:.decapod/config.toml` SHA-256 to separate historical results from current applicability, and enforces deterministic watermarked pagination (`spv1:<offset>:<watermark>`).

## Provider-Independent Daemonless & Independent-Client Interop Conformance (#2130, #2121)

- **Provider-independent offline daemonless lifecycle (`tests/daemonless_lifecycle.rs::provider_independent_daemonless_full_lifecycle_without_keys_or_cloud_2130`)**: Strips all model-provider, forge, proxy, and Cloud environment variables and isolates `HOME`/`XDG_*` to an empty temporary directory, verifying that `decapod init`, `docs ingest`, `session acquire`, `rpc --op agent.init`, `todo add`, and `todo claim` complete offline against repository-local `.decapod/data/decapod.db` with zero resident background `decapod` processes.
- **Unregistered independent-client parity & cold handoff (`tests/daemonless_lifecycle.rs::independent_unregistered_client_cli_rpc_parity_and_cold_handoff_2121`)**: Exercises previously unregistered clients (`unregistered-independent-alpha` and `unregistered-independent-beta`), verifies CLI `workspace status` and RPC `workspace.status` agree on canonical `branch` and `is_protected`, proves spoofed basic-trust caller labels (`admin-super-spoof`) fail closed on `govern policy approve`, and verifies cold release/re-claim handoff preserves canonical task identity across clients without prior chat history.

## Session-Native Cold-Replacement Continuation Recovery (#1367)

- **Canonical cold-continuation snapshot (`src/decapod/plan_governance.rs`, `tests/unit/plan_governance_tests.rs`)**: Introduces `ColdContinuationRequest`, `ContinuationProofApplicability` (`CurrentProven`, `StaleHeadMoved`, `InvalidatedByOpenDefect`, `Unproven`), `ContinuationDisposition` (`SessionRequired`, `ExternalAuthorityBlocked`, `AutonomousRecoveryRequired`, `EligibleForValidation`), `ColdContinuationSnapshot` (`decapod.cold-continuation.v1`), and `reconstruct_cold_continuation_snapshot`.
- **Session-native continuity & stale-proof invariants (`#2294`/`#1949`/`#2043`)**: Reconstructs immutable original request, refined intent, active todo IDs, protected external acceptance criteria, unproven criteria, open structural defects, unresolved contradictions, and incomplete phases strictly from `.decapod/governance.json` without originating chat history; keeps `predecessor_narrative_is_non_authoritative = true` and `no_mandatory_intermediate_human_approval = true`; flags stale proof commits when `HEAD` moves (`StaleHeadMoved`); requires a valid session fail-closed (`SessionRequired`); and preserves genuine external authority failures as typed `ExternalAuthorityBlocked` records without lowering criteria or fabricating synthetic approval.

## Read-Only Host Project Lifecycle Discovery & Governance Entry (#2144)

- **Six-state read-only discovery (`src/decapod/core/interop/native_boundary.rs`, `tests/unit/core/native_boundary_tests.rs`)**: Introduces `ProjectLifecycleState` (`UntrustedProject`, `UninitializedProject`, `ManagedCompatibleLocal`, `StaleOrIncompatibleInstallation`, `ReadOnlyEnvironment`, `RequiresAuthorizedCloudAccess`), `ProjectLifecycleDiscovery` (`decapod.host-lifecycle-discovery.v1`), `HostGovernanceEntryRequest`, `HostGovernanceEntryOutcome`, `discover_project_lifecycle_state`, and `evaluate_host_governance_entry`.
- **Fail-closed host entry invariants**: Discovery always sets `discovery_is_read_only = true` and `discovery_grants_mutation_permission = false` without creating directories, files, or SQLite stores; untrusted projects fail closed before reading repository config; uninitialized repositories require explicit `explicit_init_permitted`; stale/incompatible installations and read-only environments refuse automatic mutation; and Cloud-configured repositories require `cloud_authorization_present` without falling back to silent local SQLite.

## Cloud sign-in priority in workspace status

Workspace status orders the existing local Cloud session readiness blocker ahead of branch and task custody diagnostics. The same check reports protected branch restrictions, and Local workspaces retain their custody guidance.

## Evaluation timeout persistence, complete denominators, and linked-worktree gate enforcement (#2415)

- **Durable failure verdicts & immutable retry history (`src/decapod/plugins/eval.rs`):** `JudgeOutcome` separates `Judged`, `JudgeTimeout`, `MalformedInput`, `PendingJudgment`, and `UnavailableEvidence`. `EvalCommand::Judge` persists a typed `EvalVerdict` (`schema_version = "2.0.0"`, bound to `plan_id`, `variant`, `run_id`, `task_ref`, `attempt_index`, `judge_attempt`, and `supersedes_verdict_id`), archives every attempt under `eval/verdicts/history/{run_id}__attempt_{judge_attempt}.json`, and updates `EvalRun.verdict_history` *before* returning `EVAL_JUDGE_TIMEOUT` or `EVAL_JUDGE_JSON_CONTRACT_ERROR`. Duplicate `ingest-run` deliveries are idempotent while preserving prior verdict history, whereas identity reassignment fails closed with `EVAL_RUN_IDENTITY_CONFLICT`; exact duplicate `judge` deliveries replay idempotently without double counting.
- **Complete cohort denominators (`src/decapod/plugins/eval.rs::summarize_variant_eval`):** `EvalCommand::Aggregate` computes per-variant `VariantEvalSummary` scoped strictly to `(plan_id, baseline_variant)` and `(plan_id, candidate_variant)` so unrelated third variants cannot contaminate comparison metrics. Each summary preserves `expected_runs`, `observed_runs`, `missing_runs`, `judged_runs`, `judged_pass`, `judged_fail`, `timed_out_runs`, `pending_runs`, `malformed_input_runs`, `unavailable_evidence_runs`, `unresolved_runs`, `prior_timeout_history_runs`, `denominator_runs`, `judged_success_rate`, and `complete_success_rate`. When either variant has zero judged runs, `aggregate` still writes an inspectable partial aggregate artifact before exiting with `EVAL_AGGREGATE_NO_JUDGED_RUNS`. `EvalCommand::BucketFailures` resolves verdicts via `resolve_run_judgment` so timed-out, malformed, and unavailable judge outcomes are retained alongside failed runs.
- **Unified fail-closed gate & linked-worktree enforcement (`src/decapod/plugins/eval.rs::recheck_stored_eval_gate`, `src/decapod/core/workspace.rs::verify_eval_gate_for_workspace`):** `EvalCommand::Gate`, `validate_eval_gate_if_required`, and `verify_eval_gate_for_publish` share `evaluate_gate_decision_with_store`, verifying aggregate integrity (`aggregate_hash`), refusing legacy aggregates lacking complete coverage (`EVAL_AGGREGATE_COVERAGE_UNVERIFIABLE`), rejecting any unresolved/timed-out/incomplete cohorts, and re-verifying live store runs/verdicts against the stored aggregate (`EVAL_AGGREGATE_STALE_EVIDENCE` / `EVAL_AGGREGATE_STALE_PLAN`). `workspace.rs::verify_eval_gate_for_workspace` checks both `repo_root/.decapod/data` and `find_governance_root(repo_root)/.decapod/data` so linked Git worktrees cannot silently skip a required eval gate stored in the governance root.

## Remote Todo Metadata Parity & Read-Only Remote `observe.*` Bridge (#2445)

- **Lossless remote task persistence (`src/decapod/core/storage.rs`, `src/decapod/core/dactyl_todo.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/cloud_parity_matrix.rs`)**: `storage::Task` carries `r#ref` (`#[serde(rename = "ref")]`), `component`, `depends_on`, `blocks`, and `intent_anchor`. `DactylTodoStore` extends `TASK_COLUMNS` (ANSI-quoting `"ref"` for PostgreSQL and SQLite compatibility), `INSERT INTO tasks`, retry request-fingerprint serialization, `claim_task_with_lease_inner` (binding `$1..$4` in ascending positional order when `intent_anchor` is supplied), and `task_from_row` decoding. Missing parity columns in remote SQL errors or returned row shapes fail closed with `REMOTE_TODO_SCHEMA_INCOMPATIBLE` without falling back to local SQLite.
- **Bounded strictly read-only remote `observe.*` seam (`src/decapod/core/observability_projections/snapshot.rs`, `qualification.rs`, `specs.rs`, `timeline.rs`, `workspace.rs`, `validation_plan.rs`, `supervisory.rs`)**: Introduces `RemoteTaskReadAdapter`, `DactylRemoteTaskReadAdapter` (`AccessMode::ReadOnly` via `DactylTodoStore::read_bridge` and `list_tasks_readonly_bounded`), `RemoteReadDiagnosticKind` (`BackendUnavailable | ScopeMismatch`), `RemoteReadDiagnostic`, `ReadonlyTaskReadOutcome`, `read_tasks_readonly_with_remote_adapter`, and `apply_remote_task_read_outcome`. Cloud-configured repositories resolve identity through `repo_identity::resolve_repository_identity`, attach non-interactively via `cloud_client::connect_existing_read_only`, and surface explicit diagnostics when offline, unauthenticated, schema-incompatible, or scope-mismatched—never consulting local SQLite (`implicit_fallback_occurred == false`).
- **Datastore logical contract alignment (`docs/datastore-v2/logical_contract_v1.json`)**: Registers `observe.remote.read_bridge` in `local_cloud_coverage_matrix.supported_operations`, registers `observe.evidence_ref` and `observe.discover` in `read_side_observation_operations.operations` (matching `ALLOWLISTED_OBSERVE_RPC_OPS` and `build_observation_capability_matrix()` 1-to-1 without overclaiming hosted operational parity), and updates `inventory_digest`.

## Zero-Config Committed-Tree Repository Discovery (`src/decapod/core/discover.rs`, #2458)

- **Read-only, zero-egress committed-tree scanner**: `discover_repository` and `project_discover` inspect committed Git trees via `git --no-optional-locks` with `GIT_OPTIONAL_LOCKS=0`, `GIT_TERMINAL_PROMPT=0`, `ls-tree -r --full-tree -z`, and batched `cat-file --batch` under bounded file (`max_files`), content-file (`max_content_files`), and byte (`max_content_bytes`) budgets. Discovery executes before startup migrations, sessions, or storage locks, skips symlinks (`120000`) and submodules (`160000`), ignores untracked working-tree files, and performs zero filesystem mutations (`read_only = true`, `zero_egress = true`, `mutations_performed = 0`).
- **Anchored detection & baseline seed**: Anchors every `DiscoverReport` (`decapod.discover.v1`) to `(repo_id, commit_sha, tree_sha, hash_alg, branch, tag)`. Classifies languages, build systems and manifests (parsing Cargo workspace members via `toml::from_str::<toml::Value>` and npm scripts), CI workflows (GitHub Actions, Buildkite, GitLab CI, Jenkins, CircleCI, Azure Pipelines), IaC/deployment definitions (Terraform, OpenTofu, Pulumi, Helm, Kustomize, Docker, Docker Compose, Cloudflare Workers, Vercel, Fly.io, Serverless, CloudFormation, Kubernetes, ArgoCD), database migrations, API specs (OpenAPI, Protobuf, GraphQL, AsyncAPI), `.env.example`-style declared key names only (`parse_env_template_key_names`), and static CBOM cryptographic algorithm occurrences. Emits non-destructive `.decapod/config.toml` / `decapod-group.toml` suggestions (`written_to_disk = false`) and a `decapod.causal-graph.v1` baseline node/edge seed.

## Human-in-a-Pipeline Intent Intake & External Ticket Binding (`src/decapod/core/intent_intake.rs`, #2464)

- **Canonical intake contract (`decapod.intent.intake.v1`)**: `parse_external_intent_uri` validates and canonicalizes `github:`, `jira:`, `linear:`, `gitlab:`, `shortcut:`, `servicenow:`, and `prompt:<64-hex-sha256>` URIs while rejecting whitespace, control characters, path traversal, and unsupported schemes. `admit_intent_intake` hashes the canonical intent prompt (`intent_prompt_sha256`), invokes `agent_eval::evaluate_prompt` fail-closed (`INTENT_INTAKE_PROMPT_SAFETY_BLOCKED` on non-allow verdict), and records `submitted_by_principal`, `prompt_safety_verdict`, `sync_policy` (`intake_only | mirror_verified_status`), and `bound_task_id`.
- **Zero-migration carrier & read-only outward projection**: Persists `external_intent_uri` in the existing task `ref` column across Local SQLite and remote Dactyl backends without adding database tables, surfaces `external_intent_uri` in `todo add/list/show` and `observe.timeline` (`TimelineEntry.external_intent_uri` and `ActivityTimelineProjection.task_external_intent_uris`), and constructs read-only `decapod.intent.proof-projection.v1` status summaries via `build_verified_status_projection` (`outbound_mutation_performed = false`, `requires_human_approval = true`).

## Commit-Throughline Causal SDLC Graph & Zero-Write Inquisition Architecture (#2446, #2447)

- **Closed-loop 6-stratum taxonomy & dual-hash revision anchoring (`src/decapod/core/evidence_query.rs`, `src/decapod/core/causal_graph.rs`, `src/decapod/core/schemas.rs`, `src/decapod/core/events.rs`)**:
  - Extends `SemanticEntityKind` with 6 closed-loop strata (`IntentAndGovernance`, `WorkAndCustody`, `CodeAndStructure`, `EpistemicAndProof`, `BuildProvenanceAndInfra`, `DeliveryRuntimeAndFeedback`), adds `CryptographicBinding` and `ExternalObservation` `RelationshipBasis` variants, bi-temporal `TemporalFacets`, dual SHA-1 (40-hex) / SHA-256 (64-hex) `RevisionAnchor`, and the `OBSERVATIONS` unified event stream.
  - Defines lazy SQLite projection/observation DDL (`CAUSAL_EDGES_TABLE_SCHEMA`, `EXTERNAL_OBSERVATIONS_TABLE_SCHEMA`) enforcing `CHECK(grants_readiness = 0)`, payload bounds (`<= 262144` bytes), TTL bounds (`1..=31536000` seconds), composite `(extension_id, subject_key)` keying, and content-addressed `storage_components` externalization for payloads exceeding 4 KiB without altering the pinned `docs/datastore-v2/logical_contract_v1.json` startup catalog.
  - Generalizes `src/decapod/core/cloud_observation.rs` with local-first zero-egress observation ingestion (`ingest_local_observation`, `ingest_local_observation_json`) enforcing fail-closed secret detection (`OBSERVATION_SECRET_DETECTED`), explicit `unanchored_sha` honesty, and fail-closed `OBSERVATION_REMOTE_TRANSPORT_DELEGATED` refusal on hosted remote backends without silent SQLite fallback.
- **Physically zero-write 5-query Inquisition Engine (`src/decapod/core/inquisition/{mod,impact,coverage,root_cause,delivery_chain,handoff}.rs`, `src/decapod/core/causal_attribution.rs`, `src/decapod/plugins/decide.rs`, `src/decapod/plugins/selective_test.rs`)**:
  - Executes exclusively over `capture_observation_with` and temporary WAL-copied `open_sqlite_readonly` (`PRAGMA query_only = ON`) snapshots, reusing the `#2247` zero-write RPC bypass (`ALLOWLISTED_OBSERVE_RPC_OPS`) so CLI (`decapod inquisition ...`, `decapod observe inquisition ...`, `decapod observe graph`), RPC (`inquisition.*`, `observe.causal_graph`), HTTP read-only observe server, MCP tools (`decapod_inquisition_*`), and bounded `context.resolve` / `DeterministicContextCapsule` queries leave every repository file, SQLite database, WAL/SHM sidecar, and trace log byte-identical.
  - Generalizes `src/decapod/core/causal_attribution.rs` with domain-agnostic `SdlcAttributionScope`, `SdlcAttributionMetric`, and `evaluate_sdlc_causal_attribution` preserving temporal feasibility, scope/metric separation, traceable case-specific warrants, and `CauseUnknown` abstention + counterevidence retraction.
  - Extends `src/decapod/plugins/decide.rs` with structured ADR `RejectedAlternative` records inside `MaterialDecisionAccount` (preserving `decisions` table DDL) and `link_lesson_to_regression_task` / read-only `read_lesson_regression_bindings_readonly` loop closure consumed by `inquisition.handoff`'s zero-transcript `PortableContextBundleV2`.

## Secret Reference Custody, Extension Confinement Architecture, and Post-Quantum Merkle Compliance Engine (#2449, #2450, #2454)

- **Zero-plaintext secret custody and pluggable stores (`src/decapod/core/secret_registry.rs`, `src/decapod/core/action_admission.rs`, `src/decapod/core/confinement_assurance.rs`)**:
  - `SecretRef` (`decapod.secret.ref.v1`) and `SecretRefRegistry::from_json_str` run `reject_plaintext_in_json` and `detect_plaintext_secret_violation` before typed deserialization, blocking forbidden plaintext keys (`value`, `password`, `private_key`, `dsn`, `api_key`, `jwt`, etc.), PEM blocks, credential-bearing DSNs, JWTs, and static token prefixes.
  - `SecretStorePlugin` (`decapod.secret.store.v1`) models provider-neutral metadata observation, ephemeral lease issuance, and lease revocation across native identity/envelope providers (`OidcWorkloadIdentity`, `OsKeychain`, `KmsEnvelope`, `OpenBao`, AWS/GCP/Azure, Kubernetes ESO, 1Password/Doppler/Infisical) with `HashiCorpVaultMigration` strictly isolated as an optional legacy migration kind; `InMemorySecretStorePlugin` provides a deterministic RAM-only fixture store with zero disk persistence.
  - `ActiveSecretLease` pairs `ZeroizingBytes` (volatile-write + `SeqCst` compiler fence zeroization on drop and redacted `Debug`) with RAII auto-revocation on scope exit; `CanaryRedactor` matches raw UTF-8, lowercase hex, and Base64 encodings of leased material across child outputs and workspace diffs, emitting `ConfinementDenialCode::SecretCanaryLeakedInOutput` / `SecretCanaryLeakedInWorkspace` and triggering immediate emergency lease revocation. `classify_secret_drift` deterministically classifies all 7 static-vs-target states (`Undeclared`, `Orphaned`, `MissingInTarget`, `Unrotated`, `Expired`, `OverScoped`, `AuthUnavailable`).
- **Marketplace admission (#2764)** — The detached verifier in `src/decapod/core/extension_sdk.rs` binds a platform release signature to the active listing revision, publisher, selected manifest, actual artifact length, target, host API and dependency digest. The manifest commits to the extension ID, version, byte digest and permissions. A separate Ed25519 signature binds the GitHub user ID, device key digest, operation, challenge, policy epoch and validity interval to that release.
- **Provider-neutral infrastructure taxonomy and Universal Extension SDK (`src/decapod/core/infra_taxonomy.rs`, `src/decapod/core/extension_sdk.rs`, `src/decapod/core/action_admission.rs`)**:
  - `InfraGraph` (`decapod.infra.graph.v1`) normalizes 8 canonical zero-secret primitives (`ProviderAccount`, `Environment`, `Workload`, `DataStore`, `EdgeRoute`, `DeploymentRevision`, `SecretBinding` [key names only], `OperationalSignal`) tagged by 9 operational categories (`Compute`, `Datastore`, `Queue`, `EdgeCdn`, `Network`, `Identity`, `SecretStore`, `Observability`, `CiCd`) anchored to `DualGitCommitAnchor` with explicit `ObservationCoverage` (`Observed | Partial | Degraded | AuthExpired | PermissionDenied | Unconfigured`). `compute_infra_delta` (`decapod.infra.delta.v1`) refuses clean parity whenever coverage is incomplete.
  - `ActionClass` adds strictly `Enforced`-mode governed delivery classes (`DeliveryRollback`, `FeatureFlagKillSwitch`, `SecretRotationTrigger`, `ReleaseTrainPromote`), enforced both in `admit_action` and `evaluate_delivery_action` (`decapod.delivery.action.v1`) requiring a commit-anchored `publication_ready = true` `CommitValidationProofReceipt`, matching non-expired `DeliveryApprovalRef`, and independent `IndependentReadbackReceipt` for reconciliation.
  - `ExtensionManifest` (`decapod.extension-manifest.v1`) supports two confinement-safe carriers (`WasmComponentWasip2` with bounded fuel/memory and host-brokered `decapod:http-egress` WIT without raw sockets/FS/env, and `ScrubbedStdioJsonRpc` over `decapod.plugin.rpc.v1` under `OsContainer`/`OsProcessSandbox`), enforces `grants_readiness: false` and default-deny HTTPS egress, and is verified by `verify_extension_manifest` (`decapod ext verify`) against built-in SSRF/IP-literal/IMDS/redirect vectors, canary redaction, resource termination bounds, and digest determinism. `reference_infra_provider_catalog` and `build_reference_replay_fixture` ship deterministic offline read-only replay fixtures for Tier-1 and Tier-2 providers; live cloud network adapters remain external extensions.
- **Post-Quantum crypto-agility, zero-write CBOM, and offline Merkle compliance compiler (`src/decapod/core/crypto_agility.rs`, `src/decapod/core/compliance_pack.rs`, `src/decapod/core/org_overlay.rs`, `src/decapod/core/proof_carrier.rs`, `src/decapod/core/cloud_dpop.rs`)**:
  - `CryptoAgilityDescriptor` (`decapod.crypto-agility.v1`) explicitly versions `(sig_alg, hash_alg, kem_alg)` across classical (`Ed25519`, `EcdsaP256Sha256`, `X25519`) and NIST FIPS 203/204/205 hybrid/PQ algorithms (`MlKem768`, `HybridX25519MlKem768`, `MlDsa65`, `SlhDsaSha2_128s`, `HybridEd25519MlDsa65`, `HybridEd25519SlhDsa`) while prohibiting `Sha1LegacyGitOnly` for custody digests. Pure-Rust NIST FIPS 202 `sha3_256` runs without adding external crates; `HybridCustodyEnvelope` verifies classical Ed25519 signatures via `ring` and delegates PQ verification to an explicit `PqSignatureBackend`, honestly distinguishing `FullHybridCryptoVerified` from `ClassicalVerifiedPqStructurallyBound` when no external FIPS 204/205 verifier is plugged in.
  - `scan_repository_cbom` executes a bounded, read-only, zero-write walk (skipping `.git`, `target`, symlinks, and secret-sensitive files) to emit `CbomReport` (`decapod.cbom.v1`) classifying `WeakDeprecated`, `Classical`, `HybridPostQuantum`, and `PostQuantum` assets and `PqcMigrationReadiness`.
  - `compile_compliance_pack` and `verify_compliance_pack_offline` (`decapod.compliance_pack.v1`) evaluate declarative mappings for `soc2.v1`, `iso27001.v1`, `hipaa.v1`, `dora.v1`, and `eu_ai_act.v1`, construct a domain-separated RFC-6962-style binary Merkle tree (`0x00` leaf prefix, `0x01` interior prefix) over SHA-256 or SHA3-256 with per-leaf `MerkleInclusionProof`s, and enforce zero verdict fabrication offline.

## Wave 4 Kernel Architecture: Federation Groups, Supply-Chain Provenance, Fleet Workforce, and Tri-Mode Delivery (#2448, #2451, #2455, #2457)

- **Decoupled Core Modules (`src/decapod/core/{federation_group,supply_chain,fleet_workforce,delivery_execution}.rs`, exported from `src/decapod/core/mod.rs`)**: Keeps all four kernel domains isolated in dedicated modules with zero new external crates, zero background daemons (`INV-DAEMONLESS`), and purely additive CLI/RPC/config/validation wiring.
  - **`core::federation_group` (`#2448`)**: Parses and canonicalizes `FederationGroupManifest` (`decapod.federation.group.v1`) from TOML or JSON, verifies optional offline Ed25519 `SignedFederationGroupBundle` signatures via `ring::signature::ED25519`, scans local sibling checkouts strictly read-only (`git -c gc.auto=0` queries only, zero member-repo writes) into `GroupDiscoveryReport` (`atomic_global_snapshot = false`), computes bounded (`<= 4` hop) `observe_group_convergence` / `observe_group_blast_radius` / `observe_group_lineage` projections with explicit `unobserved`/`stale` disclosures, parses canonical `xrepo:<canonical_repo_id>:<kind>:<id>[@<sha256>]` refs (integrated into `src/decapod/plugins/federation.rs::validate_provenance`), and enforces `grants_downstream_readiness = false` in `verify_cross_repo_receipt_ref`.
  - **`core::supply_chain` (`#2451`)**: Executes bounded zero-egress static scans over `Cargo.lock`, `go.sum`, `package-lock.json`, and `Dockerfile` / `.decapod/managed/Dockerfile.decapod` pins into deterministic `SupplyChainSbomV1`, verifies `SupplyChainProvenanceV1` envelopes (offline Ed25519 + `KernelExecutionWitness` binding without ever upgrading unsigned/expired inputs to `SlsaCosignVerified`), matches runtime digests in `verify_runtime_digest` across the non-collapsing 7-state `SupplyChainProvenanceState`, wraps bounded (`<= 256 KiB`) `SupplyChainObservationUnit` envelopes, and plugs opt-in `SupplyChainPolicyConfig` (`[supply_chain]` in `DecapodProjectConfig`) into `src/decapod/core/validate.rs`.
  - **`core::fleet_workforce` (`#2455`)**: Builds secret-redacted `FleetProjectionV1` over `FleetPresence` (extending `core::fleet_coord::LeaseLifecycle`), emits SHA-256-bound `ContextCapsuleDriftReceipt` across commit/spec/policy/interface state, maintains the anti-flattening `FleetDisputeArena` keyed by `(repo_id, candidate_sha, requirement_id)` preventing silent position overwrites and self-adjudication, compiles and verifies bounded (`<= 256 KiB`) zero-transcript `HandoffEnvelopeV2` packets enforcing `LeaseLifecycle::Yielded`, `next_minimum_lease_generation = source + 1`, strict `DelegationGrant` subset narrowing, and SHA-256 tamper verification, and generates proposal-only `PostmortemProposalV1` bundles (`auto_applied = false`).
  - **`core::delivery_execution` (`#2457`)**: Implements `DeliveryPolicyV1` (`decapod.delivery.policy.v1`) resolving per-`(repo_id, ref_pattern, environment)` posture (`ObserveOnly` default, `OperatorGovernedExecute`, `AutonomousHookDelivery`) with instant rule-level and global kill-switches, emits/verifies HMAC-SHA256 signed idempotent `DeliveryHookEnvelopeV1` (`decapod.delivery-hook.v1`), gates 5-verb BYO executor dispatch (`admit_executor_dispatch`) over `ScrubbedExecutorInvocation` with ambient secret scrubbing (`scrub_executor_environment`), fails ambiguous transport readbacks closed to `DeliveryReceiptOutcome::UnknownOutcome` in `reconcile_independent_readback`, and verifies unbroken SHA-256 `DeliveryReceiptV1` chains (`grants_readiness = false`).
- **Zero-Write Read-Only Dispatch (`src/decapod/lib.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`)**: Dispatches `Command::{Group, SupplyChain, Fleet, Delivery}` and all 14 Wave 4 read/verify RPC operations early without acquiring sessions, running startup migrations, or mutating `.decapod/data/`.

## Verification Envelopes, Data Governance & Metering, Principal Authz/Federation, and Maturity Scorecards Architecture (#2452, #2453, #2456, #2459)

All four kernel contracts are isolated in dedicated, zero-new-dependency Rust modules under `src/decapod/core/` (exported in `src/decapod/core/mod.rs`) with additive, pre-startup zero-write CLI and RPC routing in `src/decapod/lib.rs`:

- **Verification depth envelopes & AI/ML lineage (`src/decapod/core/verification_envelopes.rs`)**: Uses `u64`/`u128` basis-point math (`0..=10_000`) and deterministic integer square root (`isqrt_u128`) to compute 95% Wilson score intervals (`wilson_interval_95_bps`), retry anti-masking (`evaluate_flakiness`), mutation/fuzz depth (`evaluate_mutation_fuzz`), hardware-pinned performance deltas (`evaluate_perf`), 5-state non-collapsing Chaos/DR freshness (`evaluate_chaos_dr`), composite conservative aggregation (`evaluate_verification_envelope`), and content-addressed AI/ML lineage + epistemic gate separation (`evaluate_ai_lineage` importing `crate::core::epistemic_claims::KnowledgeStatus` and `crate::core::model_assets::valid_revision`).
- **Schema compatibility, metadata-only privacy/egress & exact-integer metering (`src/decapod/core/data_metering.rs`)**: Implements self-contained static parsers/comparators for SQL DDL, Protobuf messages, JSON Schema, OpenAPI 3.x, and GraphQL SDL (`classify_schema_diff`), TOML catalog parsing (`parse_data_governance_toml`) + field-name-only sink/egress auditing (`audit_data_governance`), and exact-integer `u64`/`u128` commit-correlated resource accounting (`build_resource_metering_report`, `ingest_focus_usage_records`, `check_resource_regression`) with zero floating-point types.
- **Principal identity, compositional RBAC/ABAC/ReBAC & federation (`src/decapod/core/principal_authz.rs`)**: Implements SPIFFE URI validation (`is_valid_spiffe_id`), algorithm-agile principal verification (`validate_principal`), hierarchical `Org -> Unit -> Team -> RepoGroup -> Repo -> Environment -> Resource` scope coverage (`HierarchicalScope::covers`), bounded cycle-safe BFS ReBAC graph traversal (`rebac_holds`, max depth 4), compositional fail-closed evaluation (`evaluate_compositional_authz`), a non-invasive `principal_to_actor_grant` bridge onto `crate::core::compositional_authority::ActorGrant`, and bidirectional OIDC/SAML/SPIFFE/X.509 validation (`validate_federation_descriptor`).
- **Evidence-backed maturity scorecards (`src/decapod/core/scorecard.rs`)**: Implements built-in 7-domain rubric construction (`default_production_readiness_rubric`), read-only TOML/JSON rubric discovery (`resolve_repo_rubric_read_only`), physically read-only repository fact collection (`collect_repo_evidence_read_only` touching zero SQLite/lock/session state), exact-integer `ExactRatio` denominators, strict min-tier group ceiling (`compute_group_tier`), and optional minimum-tier policy checks (`evaluate_scorecard`, `evaluate_repo_scorecard_read_only`).

## Wave 6 Governance Kernels: Counterfactual Simulation, Autonomous Maintenance, Formal Proof Lane, and PQ Archival Sealing (#2460–#2463)

All four Wave 6 subsystems are implemented as decoupled, zero-new-dependency Rust modules under `src/decapod/core/` with additive CLI/RPC wiring in `src/decapod/cli.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/core/docs_cli.rs`, and `src/decapod/lib.rs`, qualified end-to-end by `tests/wave6_pinnacle_roadmap.rs`:

- **Counterfactual simulation kernel (`src/decapod/core/counterfactual_sim.rs`)**: `simulate_counterfactual` ingests optional read-only `git diff --no-ext-diff` (`GIT_OPTIONAL_LOCKS=0`), in-memory unified patches (`parse_unified_diff`), and structured `ProposedMutation` lists; performs bounded read-only intra-repo reverse-reference scanning (`MAX_SCAN_FILES = 2048`); classifies SQL lock/destructive DDL, breaking public API removals, wildcard IAM/secret drift (with credential redaction), dependency manifests, compliance controls, and historical priors in exact integer basis points (`0..=10_000`); emits `SimulationReport` (`decapod.simulation-report.v1`) with canonical `report_sha256` and mandatory `unobserved_disclosures`; and enforces all non-authority invariants in `verify_simulation_report`.
- **Policy-bounded autonomous maintenance evaluator (`src/decapod/core/maintenance_program.rs`)**: `validate_program_contract` and `evaluate_maintenance_candidate` adjudicate `MaintenanceProgramContract` (`decapod.maintenance-program.v1`), `MaintenanceExecutionState`, and `MaintenanceCandidateProposal` across all 4 `MaintenanceProgramClass` variants using exact `u64`/`u128` arithmetic, canonical path allowlist/forbidden-prefix checks (`canonicalize_repo_path`), monotonic retry ceilings, consecutive-validation-failure and stale-baseline circuit breakers, causal lineage verification (`MaintenanceCausalLineage`), and `MaintenancePolicyVerdict` (`decapod.maintenance-evaluation.v1`) with `verdict_sha256`.
- **Formal proof artifact lane (`src/decapod/core/formal_proof.rs`)**: Defines `VerifyLaneClass::FormalProof`, `FormalProverKind` (`Kani`, `TlaPlus`, `Verus`, `Lean`, `PropertySymbolic`), 5-way `FormalVerificationOutcome`, `FormalCommitAnchor` (SHA-1/SHA-256), `CausalInvariantBinding` + `GuardedFileDigest`, reference output parsers (`parse_kani_output`, `parse_tla_tlc_output`, `parse_verus_output`, `parse_lean_output`, `parse_property_symbolic_output`), counterexample bridge (`FormalCounterexampleTrace::to_bounded_counterexample_input`), read-only guarded-file digest collector (`collect_guarded_file_digests_read_only`), and fail-closed `verify_formal_proof`.
- **Federated post-quantum attestation & 30-year archival custody (`src/decapod/core/pq_archival_seal.rs`)**: Implements `FederatedAttestationEnvelope` (`decapod.federated-attestation.v1`), `ArchivalCustodySeal` (`decapod.archival-seal.v1`), `ArchivalRenewalLink`, `DualGitCommitAnchor`, `HybridCustodySuite` (`ClassicalSignatureAlg::Ed25519` + NIST `FIPS-203` `ML-KEM`, `FIPS-204` `ML-DSA`, `FIPS-205` `SLH-DSA`), deterministic selective-disclosure Merkle roots (`compute_claims_merkle_root`), `CustodySigningKey` (`ring::signature::Ed25519KeyPair`), `publish_federated_attestation`, `create_archival_custody_seal`, `append_archival_renewal`, and completely offline verifiers (`verify_federated_attestation_offline`, `verify_archival_seal_offline`). Native offline execution verifies Ed25519 signatures and domain-separated PQ transcript bindings; external FIPS-204/205 lattice/hash signature verification remains explicitly modeled via `PqDescriptorVerificationMode`.

## Full-Payload, Session-Bound Ed25519 DPoP Request Signing & Dactyl Transport Binding (#2041)
- **Versioned `decapod_req` v1 integrity & deterministic verification (`src/decapod/core/cloud_dpop.rs`)**:
  - Introduces `DpopRequestIntegrity` (`version = 1`, `target_sha256`, `body_sha256`, optional immutable `scope`), `DpopSigningRequest`, `DpopFullRequest`, `DpopRequestExpectation`, `DpopReplayGuard` (bounded deterministic `BTreeMap` `jti` replay cache with skew-window expiry eviction), and `verify_dpop_request_proof`.
  - Normalizes canonical origin and `htu` authority (lowercasing scheme/host, stripping default `:443`/`:80` ports, rejecting userinfo/whitespace/control characters) and computes `dpop_target_sha256` (`SHA-256(canonical_htu [+ "?" + query])`) and `dpop_body_sha256` (`SHA-256(exact_body_bytes)`) identically to `dactyl-db 0.29.0::RequestProofIntegrity`.
  - Extends `DeviceKeyMaterial::{sign_dpop_request_proof, sign_dpop_proof_with_integrity}` and `VerifiedDpopClaims.decapod_req`, performing constant-time comparison across `jkt`, `ath`, `target_sha256`, and `body_sha256` and recording `jti` in `DpopReplayGuard` strictly after cryptographic and claim checks succeed.
- **Least-authority `DeviceDpopSigner` & `ContainerBrokerDpopSigner` (`src/decapod/core/cloud_dpop.rs`, `src/decapod/core/container_signer.rs`)**:
  - `scoped_device_dpop_signer` binds `DeviceDpopSigner` to exact `bound_origin`, immutable `bound_repository`, active session `expected_ath` (without retaining raw token bytes), `require_request_integrity = true`, and `require_session_binding = true`, consuming finalized `dactyl_db::RequestProofInput::request_integrity()` digests and never returning `RequestProof::bearer()`.
  - `ContainerSignRequest` adds optional `request_integrity: Option<DpopRequestIntegrity>`, forwarded by `ContainerBrokerDpopSigner` over the Unix socket; `ContainerSignerPolicy::sign_request` enforces audience pinning (`CONTAINER_SIGNER_AUDIENCE_MISMATCH`), session `ath` anti-substitution (`CONTAINER_SIGNER_SESSION_MISMATCH`), immutable `decapod_req.scope == allowed_repository` (`CONTAINER_SIGNER_WRONG_REPOSITORY`), version/digest validation (`CONTAINER_SIGNER_INVALID_INTEGRITY`), and mandatory integrity + session binding on `FIRST_PARTY_CLOUD_ORIGIN` (`CONTAINER_SIGNER_INTEGRITY_REQUIRED`, `CONTAINER_SIGNER_SESSION_REQUIRED`).
- **Fail-closed Decapod→Dactyl transport handoff (`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_proof.rs`, `src/decapod/core/dactyl.rs`, `src/decapod/core/error.rs`)**:
  - `resolve_request_proof_signer_for_bearer` fails closed with `CloudAuthErrorCode::DeviceProofRequired` before network I/O when `FIRST_PARTY_CLOUD_ORIGIN`, strict policy, or a `dpc_at_` token lacks a device signing key or encounters a `DECAPOD_CLOUD_AUTH_SCHEME=bearer` downgrade attempt.
  - `cloud_client::{enroll_device_raw, exchange_device_session_raw, refresh_device_session_with_connector, resolve_operational_session, revoke}`, `DactylProofControlTransport::from_storage_context`, and `DactylBridge::from_storage_context` attach scoped signers alongside `CloudConnector::with_strict_request_proof()` so Dactyl enforces fail-closed anti-downgrade across initial requests and `401 use_dpop_nonce` retries while preserving first-login PKCE/OAuth bootstrap and local SQLite routes.

## Hosted-Runner Capacity Classification and Sealed Workflow Rerun Architecture (#2069)
The GitHub Actions preflight controller separates metadata polling, job-level failure classification, sealed rerun authorization, and single-attempt custody collection across four narrow boundaries:
- **Authenticated job inspection & pure classification (`src/decapod/core/snapshot_provider/github_artifacts.rs`, `src/decapod/core/snapshot_provider/automatic.rs`)**: `GithubObservedJob` captures `runner_id`, `runner_name`, `labels`, `created_at`, `started_at`, and `completed_at` from the already-sealed `GET /actions/runs/{run_id}/attempts/{attempt}/jobs` inventory and exposes `is_unacquired_hosted_runner_cancellation` plus RFC 3339 `queued_duration_secs`. `classify_github_workflow_failure` requires an eligible run conclusion (`failure` or `cancelled`), zero non-capacity failing/acquired-cancelled jobs, and at least one unacquired hosted-runner cancellation before returning `GithubWorkflowFailureClassification::UnacquiredHostedRunnerCapacity`.
- **Sealed rerun authorization & execution (`src/decapod/core/snapshot_provider/read_authorization.rs`, `src/decapod/core/snapshot_provider/mod.rs`, `src/decapod/core/external_action.rs`, `src/decapod/lib.rs`)**: `AuthorizedGithubWorkflowRerun` seals the exact `POST repos/{owner}/{repo}/actions/runs/{run_id}/rerun` command bound to repository, workflow path, run ID, failed attempt, candidate HEAD, workspace branch ref, and accepted base. `OfficialCli::execute_github_rerun` validates `CommandSpec::authorize_github_workflow_rerun`, delegates policy authorization to `external_action::authorize_github_workflow_rerun` (`ExternalCapability::PreflightRetry`), enforces HTTP `200`/`201`/`202` success and `401`/`403` -> `PermissionDenied`, and keeps `PublicGithubReads` read-only (failing closed with `NotFound`).
- **State-machine attempt fencing & custody persistence (`src/decapod/core/snapshot_provider/automatic.rs`, `src/decapod/core/validation_runtime/snapshot.rs`, `src/decapod/core/validation_runtime.rs`)**: `wait_for_source_runs_with_retry_policy` tracks `github_retries_used` and `github_awaiting_attempt` per workflow so only controller-initiated `failed_attempt -> failed_attempt + 1` transitions on the same `run_id` are admitted (tolerating eventual-consistency polls showing the prior attempt while continuing to reject unexpected external run/attempt movement), leaves already-passing sibling workflows untouched, preserves pure read-only `TerminalSourceRuns::recheck`, persists `github-runner-capacity-retries.json` (`decapod.github-runner-capacity-retries.v1`) alongside `github-stage-timing.json` on both recovery and exhaustion, and maps exhausted retries to blocker code `HOSTED_RUNNER_CAPACITY_EXHAUSTED` (allowlisted in `src/decapod/plugins/verify.rs::SAFE_BLOCKER_LABELS`).

## CI `musl-publication` Timeout Next-Hop Admission Architecture (`#2487`, Step 1)
- **Path-bound next-hop workflow digest (`src/decapod/core/readiness_profile.rs`)**: Declares `MUSL_TIMEOUT_WORKFLOW_DIGEST` (`sha256:35d8a88dd14c6afeb76c58421a43e4be7fb1c96b16cba2cf25b51399fdaa86d6`), appends `(".github/workflows/ci.yml", MUSL_TIMEOUT_WORKFLOW_DIGEST)` to `reviewed_next_hop_workflow_digests()`, and includes `MUSL_TIMEOUT_WORKFLOW_DIGEST` in `SourceInventory::consumer_proof()` alongside `ATTEMPT_SCOPED_WORKFLOW_DIGEST` and `ATTEMPT_SCOPED_WORKFLOW_DIGEST_V2` so `ConsumerProof::Separate` remains invariant across the Step-2 transition.
- **Exact Step-2 fixture & regression verification (`tests/fixtures/ci_musl_timeout_2487.patch`, `src/decapod/core/readiness_profile/tests.rs`, `tests/source_ci_profile_policy.rs`)**: Stores the exact 1-line Step-2 unified diff raising `musl-publication` `timeout-minutes` from `20` to `40`, proves via `musl_timeout_workflow_admits_only_the_reviewed_patch_and_preserves_checks` that applying the patch to current `.github/workflows/ci.yml` produces `MUSL_TIMEOUT_WORKFLOW_DIGEST` with zero other line diffs and identical `catalog_shape` on both `Provider::GithubActions` and `Provider::Buildkite` while failing closed with `PlanningFailure::ControllerContractUnsupported` on other workflow paths, and updates `tests/source_ci_profile_policy.rs::workflow_consumer_proof` to recognize `MUSL_TIMEOUT_WORKFLOW_DIGEST` as `ConsumerProof::Separate`.

## Knowledge Unified Attribution, Pre-Truncation Conflict Pipeline, and Scope Defense (#2493)
- **Shared event-projection attribution (`src/decapod/plugins/knowledge.rs`):** `apply_retrieval_feedback_event` is invoked uniformly by `read_knowledge_event_projections_on_conn` (consumed by both `resolve_context` and `load_feedback_counts_by_entry` -> `resolve_applicable_lessons`). It validates outcome tokens, filters IDs against non-empty `returned_ids`, deduplicates repeated IDs within one event via `BTreeSet`, attributes `item_ratings` separately into `ExplicitItemFeedbackSummary` without double counting, and routes empty, wildcard (`*`, `all`), out-of-result, or ambiguous multi-ID `used_ids` into `unattributed_feedback` rather than falling back to `returned_ids`.
- **Canonical scope matching & pre-truncation bounded assembly (`src/decapod/plugins/knowledge.rs`):** `canonicalize_applicability_scopes` trims, lowercases, and deduplicates applicability scopes inside both `validate_lesson_record` (write admission) and `resolve_applicable_lessons` (read-time protection for legacy rows). `scope_matches_target` normalizes leading `./` and trailing `/` and permits only exact equality or `'/'`-delimited directory prefix matches, rejecting suffix-only filename matches. `resolve_applicable_lessons` filters non-active, unsafe/malformed-provenance, expired, opted-out external advisory, negative-scope, and mismatched records first; ranks deterministically by `(is_approved_policy DESC, relevance_score DESC, entry_id ASC)`; computes `LessonConflict` sets over all eligible active entries before truncation (skipping advisory conflicts whenever a binding `ApprovedPolicy` governs that scope); and packs serialized `LessonRetrievalResult` bytes within `max_capsule_bytes` reserving conflict diagnostics first (with compact fallback), capping omitted diagnostics (`MAX_OMITTED_DIAGNOSTICS = 16`, bounded title/detail), and emitting `coverage_incomplete`, `omissions_truncated`, `conflicts_truncated`, `emitted_omitted_count`, and `emitted_conflict_count`.

## Protected Required-Case Evaluation, Observation Digests, and Fail-Closed Live Recheck (#2495)
- **Immutable observation binding (`src/decapod/plugins/eval.rs`):** `compute_observation_digest` hashes the immutable run observation fields (`plan_id`, `run_id`, `variant`, `task_ref`, `attempt_index`, `slot_index`, `supersedes_run_id`, `status`, `failure_reason`, `duration_ms`, `cost_usd`, `trace_hash`, `deterministic_criterion_passed`, `fixture_version`, `criterion_version`, `input_digest`) independently of `verdict_ref`/`verdict_history`. In `EvalCommand::IngestRun`, matching `observation_digest` replays idempotently, whereas a differing digest archives the prior run in `EvalRun.observation_history`, writes a hash-versioned trace bundle without overwriting the original trace, preserves `verdict_history`, detaches `verdict_ref = None`, and sets `latest_judge_outcome = Some(JudgeOutcome::PendingJudgment)`. `EvalCommand::Judge` binds `EvalVerdict.observation_digest`, `trace_hash`, and `input_digest = compute_judge_input_digest(observation_digest, payload)`, and `verdict_matches_run` + `resolve_run_judgment_detailed` enforce exact `run_hash`, `trace_hash`, `observation_digest`, and `verdict_hash` parity.
- **Per-run evidence manifest & required-case adjudication (`src/decapod/plugins/eval.rs`):** `evaluate_variant_coverage_with_resolver` excludes runs superseded by `supersedes_run_id` from active denominators while retaining every historical attempt in a canonical sorted `Vec<EvalRunEvidenceRecord>` hashed into `EvalAggregate.evidence_manifest_digest`, and enforces `deterministic_criterion_passed == Some(false)` over judge `success: true`. For plans declaring `required_cases`, `evaluate_required_cases_with_resolver` inspects every `1..=planned_slots` per variant deterministically, surfacing `EVAL_REQUIRED_CASE_REGRESSED`, `EVAL_REQUIRED_CASE_FAILED_BOTH`, `EVAL_REQUIRED_CASE_CRITERION_FAILED`, `EVAL_REQUIRED_CASE_UNRESOLVED`, or `EVAL_REQUIRED_CASE_INCOMPARABLE` with exact case and evidence refs. Cross-plan comparisons over policy-versioned or required-case plans require both `--policy-version` advancement on oracle/case changes (`EVAL_POLICY_VERSION_BUMP_REQUIRED`) and an explicit `--comparability-decision` (`EVAL_COMPARABILITY_DECISION_REQUIRED`).
- **Fail-closed missing-plan and swap detection (`src/decapod/plugins/eval.rs`):** `evaluate_gate_decision_with_store` compares live `evidence_manifest_digest` and `required_case_results` against stored `EvalAggregate` values (naming diverged run/case subjects even when pass counts stay constant) and fails closed with `EVAL_EVIDENCE_UNAVAILABLE` whenever `eval/plans/<plan_id>.json` or required run/trace files are absent, accepting a self-contained `PortableEvalSnapshot` (`--embed-portable-snapshot`) only when `verify_portable_snapshot` cryptographically verifies `snapshot_digest`, `plan_hash`, coverage summaries, `evidence_manifest_digest`, and required-case evaluations.

## Dependent Proof Invalidation, Offline Decision-Version Reverse Trace, and Semantic Inventory Architecture (#2492, #2494, #2277)
- **Order-invariant 4-disposition dependent proof invalidation (`src/decapod/core/obligation_ledger.rs`, `src/decapod/core/trajectory.rs`, `src/decapod/plan_governance.rs`, `src/decapod/core/observability_projections/supervisory.rs`)**:
  - Groups `CurrentDependencyRevision` inputs by `dependency_id` into `BTreeMap<&str, BTreeSet<CanonicalRevisionRow>>` so exact repeats are idempotent and delivery order never alters outcomes. Resolves explicit authorized `DependencyRevisionSupersession` DAGs before classifying unlinked/cyclic/forked multiples as `ConflictingDependencyRevision`, supports delta merges only against `CompleteDependencyRevisionBase { complete: true }`, and checks `defect_impacted_deps` independently of `originating_obligation_id` or revision match so direct and transitive obligations both invalidate while unrelated proofs and historical receipts stay intact.
  - Hardens `TrajectoryArtifact::canonicalized()` to normalize inner evidence/bindings, sort by `(id, canonical_json)`, and `dedup()` only exact duplicates, exposing `conflicting_dependent_proof_ids()` and `conflicting_defect_disposition_ids()` and withholding `TrajectoryVerdict::Supported` on record conflict.
  - Wires `evaluate_dependent_proof_invalidation` into `plan_governance::reconstruct_cold_continuation_snapshot_with_dependencies` (emitting `ContinuationProofApplicability::InvalidatedByDependencyBinding`) and `supervisory::project_supervisory_reentry` (emitting `ProofApplicabilityDelta` with `subject_kind = "dependent_proof"`, populating `SupervisoryReentryProjection::smallest_actionable_discrepancy`, and incrementing `stale_or_failed_evidence_count` even at unchanged `HEAD`).
- **Cross-session adopted decisions, advisory retrievals, and zero-task-ID reverse trace (`src/decapod/plugins/decide.rs`, `src/decapod/core/observability_projections/source_provenance.rs`, `src/decapod/core/recovery_plan.rs`, `src/decapod/core/evidence_query.rs`)**:
  - Removes the cross-session refusal in `decide::record_material_decision`, records `supersedes` federation edges and `decision.superseded` events across sessions, and adds `AdoptedDecisionAccount` (`ADOPTED_DECISION_MARKER`), `AdvisorySourceRef` (enforcing `authority_class == "advisory"`), `UpstreamVisibilityPolicy` (`PinnedLocal | RevalidationRequiredOnVisibilityLoss`), `record_adopted_decision`, `read_adopted_decisions_readonly`, `record_advisory_source_retrieval` (zero `decisions` rows), `evaluate_upstream_perturbation`, `record_decision_check_binding`, and `record_decision_check_observation` over existing `decisions`, `nodes`, `node_edges`, and `events` tables.
  - Implements strictly read-only `source_provenance::project_decision_version_trace` starting exclusively from `(decision_id, decision_version, optional scope)` with zero task IDs: enforces canonical `repo_id` and unambiguous `scope`, walks repository-wide supersession chains, matches explicit `decision.check.bound` events and trajectory `DependencyProofBinding` entries, reverse-traverses `obligation_edges(kind='depends_on')` via bounded BFS, preserves historical `D1` passes separately from `DependentWorkDisposition::{CurrentUnderActiveDecision, ReassessmentRequired, ObservedFailed, ReverifiedCurrent}`, detects out-of-order replay (`DECISION_TRACE_OUT_OF_ORDER_REPLAY`) and cursor watermark/seq drift (`DECISION_TRACE_OBSERVATION_CHANGED`) with `RestartRequired`, and guarantees `can_conclude_no_dependents = false` on any partial page or truncated scan.
  - Connects bounded discrepancy returns via `recovery_plan::derive_bounded_discrepancy_recovery`, `supervisory::smallest_actionable_discrepancy`, and `SupervisoryReentryProjection::smallest_actionable_discrepancy` without expanding authority or authorizing mutation, and registers `#2494` semantic relation descriptors with `TraversalSupportClass` in `evidence_query.rs`.
- **Reconciled 38-table logical contract (`docs/datastore-v2/logical_contract_v1.json`, `tests/datastore_contract.rs`, `tests/single_datastore.rs`, `tests/semantic_inventory_conformance_2277.rs`)**:
  - Updates `logical_contract_v1.json` to `v0.194.1` (`20085bec8a6f9f59a52fe4d1cb2ee81ffc63b261`), registers lazy tables `causal_edges` and `external_observations` against `PRAGMA table_info`/`index_list`/`foreign_key_list`, adds directionality/granularity/effective-time/pagination metadata across all 26 relationships, adds `source_led_reverse_provenance_2394` and `adopted_decision_reverse_trace_2494` canonical relationship paths, and recomputes canonical `inventory_digest` (`sha256:c0ae970d8008114fa0e6c83c6f0eec118ec97070f8c667b749154b2d030653f4`).

## Provider Handoff, 3-Way Post-Denial Reconciliation, R0-Only Succession, and Revocation Coverage Architecture (#2145, #2483)
- **Three-way post-denial reconciliation & kernel baseline readback (`src/decapod/core/action_admission.rs`)**:
  - Extends `ReconciliationStatus` with `DeniedWitnessedNonEffect`, `DeniedUnobservedEvidence`, and `DeniedEffectOccurredBreach` plus `ReconciliationStatus::as_str()`, binding status into `ActionEffectReceipt::receipt_digest`.
  - Adds `BoundaryObservabilityScope` (`BOUNDARY_OBSERVABILITY_SCHEMA`, constructed via `build_boundary_observability_scope`) and `ResidualTrustAssumptions` (`RESIDUAL_TRUST_ASSUMPTIONS_SCHEMA`, constructed via `default_residual_trust_assumptions`) onto `ActionEffectReceipt` (`#[serde(default, skip_serializing_if = "Option::is_none")]`), explicitly keeping `denial_alone_proves_enforcement = false`, `quorum_signatures_audit_prevent_capture = false`, `universal_operator_root_installed = false`, and documenting `#2031`/`#2043`/`#2457` as released and `#2484` as unreleased on `v0.194.1`/`origin/master`.
  - Persists kernel-issued denials with pre-denial `baseline_target_hashes` and `baseline_git_head` under `ACTION_DENIAL_DEDUPE_PREFIX` (`action_admission_denial:`) in `decapod.db::request_dedupe` inside `admit_action_authoritative`, enabling `reconcile_action_effect_authoritative` to perform independent live filesystem/Git readback (`compute_kernel_workspace_effect_digest`) that catches unauthorized post-denial disk mutations (`DeniedEffectOccurredBreach`) even if a caller falsely reports `NotExecuted`, while mirroring all three statuses onto `dactyl_action_receipts` (`Denied`, `OutcomeUnknown`, `Failed`).
- **Root-only (`R0`) succession, 5-layer verification, conflict adjudication & freshness separation (`src/decapod/core/pq_archival_seal.rs`)**:
  - Separates cryptographic signature math (`verify_ed25519_math`) from trust pinning (`check_ed25519_trust`) so `ArchivalVerificationVerdict::layers` (`ArchivalVerificationLayers`) reports `(i) seal_integrity`, `(ii) issuer_eligibility`, `(iii) scoped_delegation`, `(iv) policy_adjudication`, and `(v) observed_enforcement` (`ObservedEnforcementLayerState::NotProvidedByArchiveSeal` by default on offline archive seals) independently, alongside `admitted_keys`, `preserved_governance_records`, and `residual_trust_assumptions` (`ArchivalResidualTrustAssumptions`).
  - Adds additive `AuthoritySuccessionCertificate` (`decapod.archival-succession.v1`), `ArchivalGovernanceRecord` (`GovernanceRecordKind::{Dissent, Challenge, AuthorizedCorrection}`), `issue_authority_succession_certificate`, `sign_archival_governance_record`, and `append_archival_renewal_with_governance`, verifying `R0`-rooted key succession in `verify_archival_seal_offline` without preloading `R1`/`R2` and failing closed on `ARCHIVAL_SIGNER_OUTSIDE_SCOPE`, `ARCHIVAL_DELEGATION_SCOPE_BROADENING`, `ARCHIVAL_SELF_AUTHORIZING_AMENDMENT`, `ARCHIVAL_SUCCESSION_RULE_UNAUTHORIZED`, `ARCHIVAL_UNAUTHORIZED_SOURCE_NAME`, and `ARCHIVAL_HISTORY_REWRITE_REJECTED`.
  - Adds deterministic, input-order-invariant `adjudicate_conflicting_issuers` (`ConflictAdjudicationVerdict`, `ScopeConflictStatus::{Unanimous, ResolvedByAcceptedPrecedence, UnresolvedScopedConflict}`) preserving unrelated local scope availability, and `adjudicate_freshness_operation` (`FreshnessAdjudicationVerdict`) separating `HistoricalPortabilityStatus` from `CurrentEnforceabilityStatus` across offline expiry and out-of-order stale reconnects.
- **Fail-closed principal & delegator revocation coverage (`src/decapod/core/enterprise_auth.rs`)**:
  - Updates `auth_verify_revocation` so explicit revocations/advanced epochs always dominate and invalidate local custody immediately, while non-revoked sessions require complete, non-regressed, fresh coverage before returning `RevocationStatus::Valid` (`coverage_complete: true`).
  - Forbids unscoped scalar fallback (`RevocationFeed::principal_epoch` / `delegator_epoch`) when subject-scoped maps (`principal_epochs`/`delegator_epochs`) are non-empty or `require_subject_scoped_coverage` is set, emitting `ERR_REVOCATION_SUBJECT_COVERAGE_MISSING` (`REVOCATION_SUBJECT_COVERAGE_MISSING`), `ERR_REVOCATION_DELEGATOR_COVERAGE_MISSING` (`REVOCATION_DELEGATOR_COVERAGE_MISSING`), or `ERR_REVOCATION_COVERAGE_STALE_OR_REGRESSED` (`REVOCATION_COVERAGE_STALE_OR_REGRESSED`, checking `observed < session_epoch`, `observed_at < session.issued_at_epoch`, and `now - observed_at > max_staleness_seconds`, defaulting to `DEFAULT_REVOCATION_MAX_STALENESS_SECONDS = 300`).

## Instance-Owned Path Preservation & External TOML Configuration Architecture (#2601, #2602)
- **External configuration isolation (`src/decapod/core/external_config.rs`)**: Resolves declared `[[external_configs]]` entries strictly as namespaced application settings (`authority = "application_only"`). Enforces component-wise `symlink_metadata` / Git mode checks, canonical repo-relative paths outside `.decapod/` and `.git/`, duplicate namespace/path collision rejection, forbidden governance-key rejection, and redirect/include key rejection.
- **Accepted-policy-first upgrade engine (`src/decapod/core/instance_upgrade.rs`, `src/decapod/core/action_admission.rs`, `src/decapod/core/validate.rs`)**: Resolves `[upgrade]` and `[[external_configs]]` preservation from `<base>:.decapod/config.toml`, rejects upstream policy downgrades (`UPGRADE_POLICY_DOWNGRADE`) and candidate downgrades (`GOVERNANCE_POLICY_DOWNGRADE`), recursively splices Git trees via `git mktree -z` to preserve exact local blob/subtree OIDs, modes, and absence across upstream replacements, deletions, renames, introductions, and file/directory swaps, and separates read-only planning from clean fast-forward application.
- **Unmanaged Git boundary**: Direct unmanaged Git commands (`git reset --hard`, `git checkout --`, manual merges) bypass Decapod's upgrade plane; governed upgrades require planning, verification, and application through Decapod's upgrade contract.

## Decoupled Documentation Build Evidence & Unified Portal Ownership (#2653, #2654)
- **Active candidate build ownership (`.github/workflows/docs_sync.yml`, `assets/tools/source_ci_profile.rs`, `src/decapod/core/validation_runtime/snapshot/source_import.rs`):** Mandatory `docs-build` verification (SHA-256-verified `mdBook v0.4.40`, `assets/tools/source_ci/docs-build.sh`, `assets/tools/docs_seo.py`, and measured `SOURCE_CI_CUSTODY_ARTIFACT` upload) runs in active `.github/workflows/docs_sync.yml` (`docs-build` job) rather than the retired `.github/workflows/docs.yml` GitHub Pages deployment.
- **Unified portal publisher separation:** `DecapodLabs/decapodlabs.github.io` (`.github/workflows/docs-publish.yml`) remains the sole publishing owner for `https://decapodlabs.ai/docs/decapod/`. Product workbranch validation proves candidate documentation build/integrity independently of site publication.
- **Named inactive-workflow diagnostics (`src/decapod/core/snapshot_provider/github_artifacts.rs`):** `discover_workflow_status` names the exact `workflow_path`, `state`, and `id` whenever a required workflow is inactive or fails filename resolution, distinguishing retired non-required workflows (`docs.yml`) from unexpectedly disabled required workflows (`docs_sync.yml`).

## Replacement-Agent Clean-Clone Continuity Harness & Unified Docs Manifest Architecture (#2618, #2619)
- **Offline continuity verification harness (`tests/replacement_agent_continuity_2619.rs`, `tests/fixtures/replacement_agent_continuity_2619.json`, `#2619`)**: Composes over Decapod's read-only Git/governance verification surfaces and `MemoriaRepoStore` isolation without introducing any new runtime, daemon, orchestrator, or crate dependency.
- **Declarative product docs manifest & clean-clone walkthrough (`docs/docs.json`, `docs/book/src/workflows/clean-clone-continuity.md`, `docs/book/src/SUMMARY.md`, `#2618`)**: Declares 32 pages across four sections (`Start Here`, `Workflows`, `Concepts`, `Reference`) with zero links to `.decapod/managed/specs`.

## Cross-Principal Peer Collaboration & Composed Reconciliation Architecture (#2681)
- **Zero-new-storage event persistence (`src/decapod/core/events.rs`, `src/decapod/core/task_journal.rs`, `src/decapod/core/peer_collaboration.rs`, `src/decapod/core/effective_grant.rs`)**: Reuses the existing canonical `events` table on stream `events::TODO` through `DbBroker::with_transaction` and a targeted ascending event-type reader (`events::query_by_event_types_on_conn`), and registers non-row-mutating delegation-revocation and peer-collaboration event types in `task_journal::EXEMPT_SUFFIX_EVENT_TYPES_SQL` alongside `task.delegation.policy`/`task.delegation.reserve`, without adding any database, table, daemon, scheduler, broker, or new authority role.
- **Monotonic delegation revocation fencing (`src/decapod/core/effective_grant.rs`)**: `record_delegation_revocation_on_conn` and `revoke_delegation` persist `DELEGATION_REVOKE_EVENT_TYPE` (`task.delegation.revoke`) after verifying caller custody or grantor/recipient authority; `evaluate_effective_grant`, `enforce_task_operation_if_delegated`, `task_requires_delegated_grant_on_conn`, and `record_delegation_policy_on_conn` enforce `GrantRejectionReason::DelegationRevoked` across the full ancestor-to-descendant task lineage.
- **Four portable peer collaboration primitives (`src/decapod/core/peer_collaboration.rs`)**:
  1. `propose_scoped_peer_request` / `withdraw_scoped_peer_request` / `list_open_peer_requests` / `verify_peer_request_active_for_claim`: bounded discovery reusing `principal_authz::DelegationChain` and `effective_grant::parse_scope_spec` with enforced non-authority invariants (`can_publish = false`, `creates_custody = false`, `rewrites_intent = false`, `grants_authority = false`, `satisfies_check = false`, `widens_scope = false`).
  2. `record_gap_proposal` / `reconcile_gap_proposals`: deterministic grouping by normalized `gap_key` retaining multi-actor/multi-principal/evidence provenance across `MapsToAcceptedCriterion`, `PolicyRequiredGap`, `DuplicateMerged`, `ConflictExplicitUncertainty`, and `OutOfScopeProposalOnly` while preserving explicit uncertainty and refusing intent rewrites or authority grants.
  3. `evaluate_composed_integration`: verifies peer contributions against exact `(base_sha, composed_head_sha, composed_tree_sha)` bindings and accepted behavioral criteria without hidden oracles or manager roles, failing closed on `GreenLocalBrokenIntegration`, `LocalChecksInsufficientAlone`, `StaleComposedCheckBinding`, and `OmittedAcceptedBehavior`.
  4. `evaluate_impossibility_claim` / `record_impossibility_claim` / `recover_peer_collaboration_state`: reuses `epistemic_claims::KnowledgeStatus` to downgrade unsubstantiated impossibility assertions to `ReportedByOtherActor` (`DowngradedToHypothesis`) while persisting substantiated `DurableExplicitBlocked` records (`peer.obligation.blocked`) that remain unresolved and survive cold session replacement.

## Reflexive Verifier Closure, Rollback Gating & Promotion Separation (`#2587`)
- **Per-command Layer B Dual-Root scoping & glob/directory accuracy (`src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_runtime.rs`):** `missing_legacy_runner_entries` ignores glob/wildcard matcher arguments (such as `-p test_*.py`) and verifies regular blobs or Git trees (`git_entry_exists_at_rev`) so directory arguments never trigger false missing-legacy classifications. `verify_accepted_transition_mode` and `validation_runtime.rs` scope missing-legacy exclusions per command via `intact_accepted_commands`, ensuring an unrelated missing legacy command never disables Layer B Dual-Root Pass 1 verification for intact accepted commands.
- **Generic suite-runner test closure (`collect_suite_runner_changed_test_paths`):** `compute_dual_root_verifier_changes` detects modifications or deletions of accepted base test-suite files executed by generic runners (`unittest`, `pytest`, `cargo test`/`nextest`, `go test`, `swift test`, `jest`, `vitest`, `mocha`, `node --test`) and explicit test directories, overlaying accepted-base test bytes in Layer B Pass 1 so weakening existing assertions while introducing a defect fails closed with `ACCEPTED_BASE_VERIFIER_FAILED` without penalizing newly added tests.
- **Historical verifier rollback gating & monotonic forward rollback epochs (`detect_accepted_verifier_rollbacks`, `src/decapod/core/reflexive_assurance.rs`):** Reverting an accepted verifier file to a previously superseded ancestor blob or deleting it without an independently verified transition decision fails closed with `ACCEPTED_VERIFIER_ROLLBACK` / `ACCEPTED_VERIFIER_DELETED` + `POLICY_TRANSITION_DECISION_REQUIRED`. `AtomicPromotionState::record_forward_rollback_epoch` advances acceptance epochs monotonically (`E -> E + 1`) and revokes all prior epochs (`revoked_epochs`) so neither rolled-back nor pre-promotion receipts can be replayed.
- **Git-diff cross-check for recursive passes & uniform knowledge promotion authority (`src/decapod/core/validate.rs`, `src/decapod/core/storage_contracts.rs`):** `validate_recursive_improvement_passes_if_present` cross-checks every `RecursiveImprovementPass` against actual `git diff` paths and `reflexive_assurance::classify_reflexive_surfaces`, rejecting undeclared reflexive-surface modifications, forbidden-path edits, and unapproved reflexive changes. `validate_knowledge_promotion` enforces `approved_by != actor` (`PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED`) across all storage backends including default local SQLite, and `validate_knowledge_promotions_if_present` validates both SQLite and `backend = "state"` sidecar promotion records.

## Governed Research Corpus & Four-Plane Architectural Independence Theory (#2856, #2857)
- **Three-plane research harness separation (`docs/research/openresearch-harness/qualification-report.md`, `qualification.v1.json`):** Separates the local-first research execution harness (`alexhraber/OpenResearch` @ `98dc88ba`, 29-crate Rust workspace + `orx up` loopback UI + SQLite `crates/runs` ledger + built-in literature proxy excluding `publish_paper`), Decapod's commit-anchored governance kernel (worktree isolation, living specs, `decapod validate`, cryptographic receipts), and Memoria's Git-native temporal knowledge store (`authority_to_act = false`, zero Cargo coupling to `decapod`). Institutional manuscripts and sanitized reproducibility packages deposit into `https://github.com/DecapodLabs/research` (`studies/DL-RES-002-authority-is-not-intelligence/`) rather than modifying the upstream OpenResearch fork.
- **Four-plane transition system and five-stratum enforcement ladder (`docs/research/authority-independence/Authority_Is_Not_Intelligence.tex`, `REPRODUCIBILITY_MANIFEST.json`):** Formalizes independent composition of Intelligence (`I`), Execution (`X`), Knowledge (`K`), and Authority (`Phi`) with a bidirectional governance feedback loop (`Gamma_down` constraints/diagnostics into deliberation; `Gamma_up` fail-closed adjudication outside `I`/`X`/`K`), proves sufficient and necessary conditions for governance invariance under computational substitution via weak simulation, refinement mappings, rely-guarantee composition, and proof-carrying verification (Theorems 1 and 2), separates four distinct properties (compatibility, composability, substitutability, governance invariance), classifies five enforcement strata (`S0` cooperative behavior, `S1` post-hoc detection, `S2` governance-readiness denial, `S3` local OS/OCI mediated enforcement, `S4` independently administered remote prevention), and constructs six formal counterexamples grounded in classical CS lineage (15 foundational works) and ecosystem evidence.
