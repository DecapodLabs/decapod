- Repository signal fingerprint: `70f495253c7629e70876fd6155b4023d4ff85430589ac0b7f5045317539d5d1f`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (297 files), `tests/` (311 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`

## Outcome-Implied Responsibilities, Coverage Gate & Delivery Progression (`#1981`, `#1982`, `#1983`, `#1367`)

- **Core derivation & progression engine (`src/decapod/core/professional_defaults.rs`)**:
  - `compose_governing_request`, `classify_task_profile`, `resolve_delivery_endpoint`, `derive_professional_contract`, `summarize_duties`, `refine_duty_disposition`, `evaluate_duty_coverage`, and `advance_delivery_progression` share one pure-Rust contract across orientation, plan governance, validation, and workunit continuation, delegating direct main-merge freshness checks to `evaluate_main_merge_authorization` (`src/decapod/core/obligation_ledger.rs`).
- **Plan governance, worktree policy & workunit continuity (`src/decapod/plan_governance.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`, `src/decapod/core/workunit.rs`)**:
  - `GovernedPlan` retains `original_request`, `clarifications`, `derived_duties`, `delivery_endpoint`, and `delivery_phase` (with 3-way Git merge support in `merge_reconcile.rs`); `resolve_delivery_policy_from_repo` reads `[governance].main_merge` and `[governance].standing_pr_merge` solely via `db_maintenance::resolve_accepted_project_config`.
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

Decapod pins `dactyl-db = "=0.25.0"` in `Cargo.toml` and wires its bounded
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

- Core modules (160): `action_admission`, `agent_eval`, `agent_interop`, `analyze`, `ansi`, `artifact_clarity`, `assets`, `assurance`, `atomic`, `auth`, `authoring`, `backend`, `bounded_process`, `broker`, `capabilities`, `capability_contract`, (+144 more)
- Plugin/extension modules (25): `aptitude`, `archive`, `container`, `context`, `cron`, `decide`, `doctor`, `eval`, `federation`, `federation_ext`, `feedback`, `gatling`, (+13 more)
- Build manifests (10): `BUILD.bazel`, `Cargo.toml`, `assets/tools/laya-native/Cargo.toml`, `bindings/typescript/native/Cargo.toml`, `bindings/typescript/package.json`, `flake.nix`, `packages/pi-decapod/package.json`, `tests/fixtures/activation_conformance/greeting/Cargo.toml`, (+2 more)
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `754d9c3ed631abf229b161d0a47a7a1d338e56d3034e7a943ea09107f6f6255a`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (297 files), `tests/` (313 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->
