- Repository signal fingerprint: `70f495253c7629e70876fd6155b4023d4ff85430589ac0b7f5045317539d5d1f`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (297 files), `tests/` (311 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`

## Professional Defaults CLI, RPC, Config & Workunit Continuation Surfaces (`#1981`, `#1982`, `#1983`, `#1367`)

- **CLI (`src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  - `decapod infer orientation [--intent <TEXT>] [--task-id <ID>] [--clarification <TEXT>...] [--affected-path <PATH>...]`: emits `OrientationPacket` with `original_request`, full `derived_duties`, `duty_summary`, and `delivery_endpoint`.
  - `decapod govern plan init ... [--original-request <TEXT>] [--clarification <TEXT>...] [--affected-path <PATH>...] [--derive-duties]` and new `PlanCommand` subcommands: `derive-duties`, `refine-duty`, `verify-coverage`, and `advance-delivery`.
- **RPC & Workunit readback (`src/decapod/core/rpc.rs`, `src/decapod/core/workunit.rs`)**:
  - `context.resolve` (`GovernedPlanContext`) and `decapod govern workunit status --task-id <ID>` (`WorkUnitJournalStatus`) emit full `derived_duties` (untruncated when `>5`), `duty_summary`, `delivery_endpoint`, and `delivery_phase`.
- **Configuration & docs (`src/decapod/cli.rs`, `docs/agent/{config-schema,repository-readiness}.md`)**:
  - `[governance].standing_pr_merge` (`bool`, default `false`, `skip_serializing_if = "is_false"`) complements `[governance].main_merge` for accepted standing PR merge delegation; both docs explicitly reconcile default human merge authority with accepted standing opt-in delegation.
- **Verification suite (`tests/professional_defaults_1981_1983.rs`)**:
  - Covers terse-vs-keywordless request parity, commercial/non-code/prose proportionality, `"green tests, broken UX"` (`REQUESTED_BEHAVIOR_UNCOVERED`), vacuous checks (`VACUOUS_OR_EMPTY_CHECK`), stale `HEAD` invalidation (`STALE_DUTY_EVIDENCE`), standing PR/direct merge progression with readback-first `UnknownPendingReadback`, candidate elevation refusal (`POLICY_SELF_AUTHORIZATION_REJECTED`), and cross-agent cold `workunit` continuation (`#1367`).

## Minimal Recovery Plan RPC & Compound Error Surfaces (`#2011`)

- **Read-only RPC operation `recovery.plan`**: Registered in `src/decapod/core/rpc.rs` (`RecoveryPlanParams`, `is_read_only_rpc_op`), `src/decapod/core/interop.rs` (`OpMeta`, `read_only: true`, `session_required: false`), and `src/decapod/lib.rs` (`rpc_handlers::handle_recovery_plan`). Accepts either canonical `predicates` + `candidates` + `binding` or `op` + `symptoms` + optional `task_id`, populating missing `actor_id`, `repo_id`, `candidate_sha`, and `plan_revision` read-only from the active workspace.
- **Compound refusal envelope (`compound_error_response`)**: Exported from `src/decapod/core/rpc.rs`, returning all observed `blocked_by` entries, ordered `allowed_next_ops` (omitting write/retry ops while `reconcile_uncertain_effect` is active), and `error.details.recovery_plan` conforming to schema `decapod.minimal-recovery-plan.v1` (also attached on single-symptom `derive_failure_recovery` responses for backward-compatible consumption).
- **Typed plan fields**: `disposition` (`actionable`, `reconcile_uncertain_effect`, `human_authority_required`, `denied`, `irreducible_unknown`, `partial_only`), explicit boolean flags (`grants_authority`, `authorizes_mutation`, `human_authority_required`, `irreducible_unknown`, `denied`, `reconcile_uncertain_effect`, `recheck_before_retry`), `binding` (`binding_digest`, `invalidated_by`), `ordered_steps`, `uncovered_predicates`, `optimality_claim`, `valid_alternatives`, `rejected_or_unsupported_alternatives`, and `next_recheck_plan`.
- **Agent documentation**: Updated `docs/agent/error-recovery.md` with the compound refusal recovery contract and guardrails.

## Bounded Counterexample Producer/Consumer Interfaces (#2010)

- **`core::counterexample` (`src/decapod/core/counterexample.rs`)**: Exposes `CounterexampleArtifact`, `ExpectedCounterexampleContext`, `PolicyEnforcementMode` (`Informational` | `RequiredByAcceptedPolicy`), `RunnerSigningKey::sign_artifact`, `verify_runner_signature`, `evaluate_containment_support`, `evaluate_counterexample`, `independent_consume_counterexample_json`, `run_bounded_differential_fuzz`, `run_bounded_counterexample_command`, `to_sarif_log` (offline SARIF `2.1.0`), `evaluation_to_blockers`, and `report_out_of_band_bypass`.
- **`ValidationReport::apply_counterexample_evaluations` (`src/decapod/core/validation_runtime.rs`)**: Applies evaluated counterexamples to an existing `ValidationReport` without mutating or dropping `stage_dispositions`, returning `CounterexampleReportOutcome` (`readiness_blocked`, `preserved_proof_plan_len`, bounded `findings`, and offline `sarif`).

## Shared Cloud Context, Diagnostic PR Readback, Host Measurements & Selective CI Interfaces (`#1990`, `#1991`, `#1993`, `#1996`, `#1998`, `#2001`)

- **Cloud knowledge & context retrieval (`src/decapod/cli.rs`, `src/decapod/core/cloud_context.rs`, `src/decapod/plugins/knowledge.rs`)**: In Cloud repositories, `decapod data knowledge add` supports `--kind decision`, scoped relevance (`repo`, `task:<id>`, `path:<rel>`), and `--supersedes <id>`, while `show --id` reads retained history. `context.resolve`, `context.scope`, and `context.capsule.query` (both flag and `rpc --stdin`) emit `cloud_observation` (repository revision, optional task version, todo event watermark) when hosted context is reachable, or `status = "cloud_knowledge_unavailable"` with `cloud_unavailable_reason` without reading local SQLite.
- **Cloud `todo claim` preflight (`src/decapod/core/todo.rs`, `tests/cloud_command_path.rs`)**: Rejects `--mode shared` (`CLOUD_CLAIM_MODE_UNSUPPORTED`), out-of-bounds `--lease-seconds` (`CLOUD_LEASE_TTL_INVALID`), and explicit `--intent-anchor` (`CLOUD_CLAIM_INTENT_ANCHOR_UNSUPPORTED`) before storage dispatch.
- **PR delivery observation (`src/decapod/core/workspace_diagnostic.rs`, `src/decapod/core/workspace_publication.rs`)**: `decapod workspace diagnose --pr <number> --format json` exposes `target_pr.merge_observation`, observed merge commit, and `matches_workspace_candidate`.
- **Whole-run host measurements (`src/decapod/core/flight_recorder/outcomes.rs`)**: `decapod trace flight-recorder compare --input <file> --measurements` emits `decapod.outcome-measurements.v1` with per-run clocks, volume counters, evidence refs, and explicit missing reasons alongside existing `decapod.outcome-comparison.v1`.
- **Selective CI preparation & ETag pacing (`assets/tools/integration_shards.rs`, `src/decapod/core/snapshot_provider/github_quota.rs`)**: Exposes `integration-shards prepare-selective --output <DIR>` and `run-selective --artifact <DIR> --targets <CSV>`, plus ETag/304 conditional caching in `OfficialCli`.

## Wave 2 CLI, RPC & Assurance Interfaces (`#1886`, `#2010`, `#875`, `#1983`, `#1935`, `#1936`, `#1964`, `#1989`)

- **MCP `initialize` negotiation (#2074).** The response echoes `2025-03-26` and `2024-11-05` when offered. Other offers return `2025-03-26`. The schema exports the same two implemented revisions.

- **Read-only RPC `counterexample.evaluate` (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**: Evaluates candidate counterexample JSON in both Local and Cloud modes without session mutation, returning `{ evaluation, blockers, authorizes_publication: false, sarif? }`.
- **Verified draft warning (`workspace publish` and `workspace.publish`)**: The existing `warnings` list includes a review reminder when the final verified pull request readback reports a draft. `pr_verified` continues to describe publication admission for the observed head and base.
- **Read-only CLI `decapod govern plan delivery-handoff` (`src/decapod/cli.rs`, `src/decapod/plan_governance.rs`)**: Emits `decapod.outcome-handoff.v1` with `OutcomeHandoffState`, `EvidenceApplicability`, `grants_new_authority: false`, and at most one `actionable_human_request` when human authority is required, usable by cold observers without a worktree.
- **Grok Build trust-scoped audit (`src/decapod/core/agent_interop/registry.rs`)**: Adds `ensure_non_symlink_executable` and `evaluate_grok_trust_scoped_config_collision` (`GrokTrustScopedAuditReport`) preserving user and project `.grok/config.toml` while keeping advisory hooks separate from kernel authority.
- **Compositional authority, confinement & retrieval APIs (`src/decapod/core/{compositional_authority,confinement_assurance,retrieval_attribution}.rs`)**: Exposes `recompute_effective_scope`, `evaluate_cloud_reference_parity`, `IncrementalProjectionState`, 6-layer confinement verification, and 4-arm host-compaction retrieval attribution.

## Epistemic, Causal, Continuity & Benchmark Library Interfaces (`#2023`, `#2024`, `#2025`, `#2010`)

- **`core::epistemic_claims`**: Exposes `EPISTEMIC_CLAIMS_SCHEMA_VERSION` (`decapod.epistemic-claims.v1`), `KnowledgeStatus`, `SourceCredibility`, `AccessLevel`, `ClaimMateriality`, `EvidenceScope`, `SupportReceipt`, `MissingAccessDisclosure`, `EpistemicClaimInput`, `EpistemicClaimLedger::record_or_promote_claim`, `export_harness_epistemic_report`, and `evaluate_agent_outcome_claim` (bridging `obligation_ledger::AgentOutcomeClaim`).
- **`core::causal_attribution`**: Exposes `CAUSAL_ATTRIBUTION_SCHEMA_VERSION` (`decapod.causal-attribution.v1`), `ObservationWindow`, `AttributionScope`, `DistributionMetric`, `CausalWarrant`, `CompetingExplanation`, `MissingObservation`, `CausalAttributionRequest`, `evaluate_causal_attribution`, `CausalAttributionLedger::{evaluate_and_record, apply_counterevidence}`, and journal writers `record_causal_evaluation_event` and `record_causal_correction_event`.
- **`core::question_continuity`**: Exposes `GoverningThreadState`, `ResponseKind`, `evaluate_and_record_response`, `apply_chronology_correction`, `carry_forward`, and `verify_carry_forward_integrity` with deterministic SHA-256 round-trip checks.
- **`core::counterexample` benchmark additions**: Exposes `COUNTEREXAMPLE_BENCHMARK_SCHEMA`, `BenchmarkRunStatus`, `HeldOutTaskPair`, `ProducerActivationBudget`, `HeldOutBenchmarkReport`, and `evaluate_held_out_counterexample_benchmark`; reports keep `authorizes_publication: false` and fail closed on `EMPTY_HELD_OUT_SET` or `TASK_ID_PAIR_MISMATCH`.
- These modules add no CLI subcommand, RPC operation, or network egress in this change.

## Interactive Cloud Onboarding, Workspace Blocker & Pre-Build Contracts (`propodus#300`, `#301`, `#303`, `#304`)

- **Interactive `decapod init` & `decapod cloud login`**: Presents `Recommended`, `Decapod Cloud`, and `Customize` at Step 1; opens the sign-in URL in the browser (disabled by `DECAPOD_NO_BROWSER=1` or `DECAPOD_TEST_MODE=1`) and polls every 2 seconds (bounded by `DECAPOD_CLOUD_LOGIN_TIMEOUT_SECS`) in interactive TTYs; preserves `CLOUD_PRICING_URL` while routing interactive TUI hints to `CLOUD_SIGNUP_URL` (`https://decapodlabs.ai/signup/`).
- **`decapod workspace status` (`BlockerKind::CloudAuthRequired`)**: Serializes `"cloud_auth_required"` in `workspace.blockers` with `can_work: false` whenever `[repo].backend = "cloud"` and no valid local repository or origin-scoped Cloud session is ready.
- **`core::cloud_session::SessionStore`**: Exposes `peek_state()`, `load_origin_session()`, `save_origin_session(&Session)`, and `clear_origin_session(Option<&str>)`.
- **`core::project_specs::strip_inline_markdown` & `decapod validate --pre-build`**: Strips inline Markdown markers from README product summaries and treats freshly initialized baseline `.decapod/governance.json` files (`change: null`, valid schema) as passing `governance_document` while continuing to enforce `claims`, `plan`, and `trajectory` on active PR workbranches.

- Repository signal fingerprint: `generated`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (288 files), `tests/` (300 files)

## Cloud contributor admission and interactive login

The managed human session supplies the verified identity to the contributor access operation. The service resolves the exact originating repository and returns its operational reference. When approval is required, the terminal directs the contributor to their organization administrator.

## Conflicting continuation hints (#1367)

`decapod infer orientation --task-id` reports a conflicting `--intent` in
`known_unknowns` and in text output when the approved original is corroborated
by the matching unamended instruction lineage. A request to change the goal
uses the existing governed intent reconciliation flow.

## GitHub artifact read diagnostics (#2076)

GitHub CLI authentication-required and cancellation responses retain
distinct error kinds. An unclassified CLI failure reports its exit code.
After a remaining transport failure, validation identifies the current
handoff for `--snapshot-resume` with independently verified raw provider
archives supplied through `--provider-artifacts`.

## Descriptive managed branch topics (#2075)

A branch such as `agent/worker/docs_01m8s3txnqf6zbsw-docs-autosync-recovery`
identifies `docs_01m8s3txnqf6zbsw`. A subsequent explicit or generated task ID
still participates in the existing task-binding checks.

## Task scope during an upstream merge

`decapod govern plan check-execute` reports `SCOPE_EVIDENCE_UNAVAILABLE` for an unresolved merge, a merge from an unaccepted target, or ambiguous merge ancestry.

## Local task creation recovery

`decapod todo add` returns a local task receipt after the task, canonical task creation event, and generated commitment commit together. An uncertain command acknowledgement uses the original broker request identity. Older incomplete commitments are repaired by the supported versioned datastore activation path from their exact successful creation events.

## Harness-independent action admission, confined execution witness, and reconciliation RPCs (#2031, #1964, #2032)

`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, and `src/decapod/lib.rs` expose four schema-versioned governance RPC operations reusable across agent harnesses (`action.matrix` is `read_only = true`; `action.admit`, `action.execute_confined`, and `action.reconcile` are `read_only = false` so read-only HTTP credentials cannot consume durable nonces, launch confined execution, or mutate admission/witness state in `decapod.db::request_dedupe`):
- `action.admit` (`ActionAdmitParams`: `request`, optional `task_id`, optional `require_authoritative`, and optional `policy` / `nonce_ledger` for non-authoritative simulated dry-runs only): when `policy` is omitted, derives boundary policy, canonical root, active session, live `todo` lease generation, and live expiring target-fingerprinted `decapod.db::approvals` overrides from kernel state; reloads and merges durable worktree-scoped `#2032` provenance flow taint (`DurableFlowTaintRecord`) before evaluation; and atomically consumes the single-use nonce and persists `PersistedAdmissionRecord` plus bounded flow-taint metadata in `decapod.db::request_dedupe` via `DbBroker`. Any caller-supplied `policy` is tagged `provenance.policy_provenance = "caller_supplied_untrusted"`, `authoritative = false`, `simulated_profile = true` (and denied with `UNTRUSTED_POLICY_PROVENANCE` when `require_authoritative = true`).
- `action.execute_confined` (`ActionExecuteConfinedParams`: `request`, `execution_spec: ConfinedExecutionSpec`, optional `task_id`, optional `oci_image`): verifies active custody, persisted `Allow` admission, action-class and boundary-qualification consistency, exact `compute_execution_spec_digest` TOCTOU parity, and unchanged pre-launch workspace hashes before atomically claiming the single-use execution slot in `decapod.db::request_dedupe`; executes strictly through a kernel-launched rootless OCI container (`podman`/`docker` with live `inspect` verification of `--network=none`, `--cap-drop=ALL`, `--read-only`, canonical mounts, and admission labels) or atomic canonical workspace write (`host_mediated_workspace_wrapper`); and persists a tamper-evident `KernelExecutionWitness` (`decapod.kernel-execution-witness.v1`).
- `action.reconcile` (`ActionReconcileParams`: `request`, `observation`, optional `task_id`, optional `oci_boundary_evidence`, and optional simulated `policy`): authoritative mode (`policy` omitted) runs inside a single atomic `DbBroker::with_transaction` that verifies live custody in `decapod.db::tasks`, enforces single-winner duplicate/concurrent serialization in `decapod.db::request_dedupe`, performs independent kernel filesystem/Git SHA-256 readback, requires a matching kernel-persisted `KernelExecutionWitness` via `require_causal_execution_witness` (cross-checking optional `oci_boundary_evidence` runtime and `container_id`), and commits the single-use reconciliation marker. Caller-supplied `policy`, missing witnesses, unmediated writes, or mismatched decoy container IDs always fail closed (`governed_ready = false`).
- `action.matrix`: returns `decapod.host-enforcement-matrix.v1` separating `enforced`, `cooperative`, `unsupported`, and `not_run` across `oci_container_mediated_wrapper`, `host_mediated_workspace_wrapper`, `host_cli_hook_adapter`, `direct_unmediated_host_tool`, and `simulated_fixture_profile`.

### Local session lease reconciliation

For an unassigned task, `todo work-claim` omits an orphaned lease deadline and reports an unspecified lease state. It preserves active and expired deadline observations on tasks with an assignee.

## Managed `AGENTS.md` shared-substrate contract surface (#2191)

The managed `AGENTS.md` entrypoint generated by `src/decapod/core/assets.rs::template_agents()` and rendered with release-bound headers by `src/decapod/core/entrypoint_integrity.rs::render_entrypoint()` preserves every mandatory command block, gate (`decapod eval --stdin --format json`, `decapod docs ingest`, `decapod todo claim`, `decapod workspace ensure`, `decapod infer orientation`, `decapod validate`), twelve Golden Rules, request-context vs todo-coordination boundaries (`TODO_PROJECTION_MISSING`), normative invariants, operating notes, and validator anchors while staying within the accepted baseline size budget (16,160 UTF-8 bytes vs 16,164 baseline; 2,054 whitespace-delimited words vs 2,073 baseline; 118 body lines / 120 rendered lines). Harness entrypoints (`CLAUDE.md`, `GEMINI.md`, `CODEX.md`) preserve parity via `agent_entrypoint_body()` and their 70-line ceiling by delegating directly to `AGENTS.md`, and all four release-bound entrypoints plus `.decapod/managed/Dockerfile.decapod` regenerate through the supported `decapod init` lifecycle rather than hand-edited fingerprints.

## Cloud resilience CLI and RPC diagnostic parity (#2163)

When a mutation outcome is uncertain, the response retains the authoritative readback requirement even when its service status reports temporary unavailability or maintenance. This applies to both ordinary and administrative Cloud operations.

`CloudAuthDiagnostic` (`src/decapod/core/error.rs`),
`cloud_todo_operation::Diagnostic` (`src/decapod/core/cloud_todo_operation.rs`),
`rpc::derive_failure_recovery` (`src/decapod/core/rpc.rs`), and
`classify_decapod_error_for_rpc` / `print_cloud_auth_json_if_needed`
(`src/decapod/lib.rs`) expose a portable, machine-readable `CloudFailureClass`
(`failure_class`) alongside optional bounded `retry_after_seconds`,
`request_id`, and `readback_required` across both CLI `--format json` and RPC
error `details`:

- `resource_limit`: usage or capacity limit reached; no blind retry and no
  internal provider disclosure.
- `authorization_denied` / `authentication_required`: revoked, expired, or
  unauthorized authority fails closed immediately with no automatic authority
  renewal.
- `service_unavailable` / `maintenance`: temporary service interruption before
  mutation commit; preserves committed Cloud backend and existing session,
  surfaces bounded `retry_after_seconds`, and omits enrollment or purchase
  prompts.
- `retryable_read`: provably read-only transient fault eligible for bounded
  jittered retry under `ReadRetryPolicy::bounded()`.
- `state_conflict`: optimistic or claim conflict failing closed with fresh-read
  guidance.
- `unknown_mutation_outcome`: post-dispatch or lost-acknowledgement mutation
  failure with `readback_required: true` and preserved `request_id` or
  `operation_id` requiring authoritative Cloud readback before any retry.

## Externally provisioned workspace CLI and status contracts (#2215)

- **`decapod workspace attach --task-id <id> [--external-ref <ref>]` (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/workspace.rs`)**: Explicitly adopts the current externally provisioned Git worktree into Decapod authoring custody for the caller's already-claimed task without requiring `.decapod/workspaces/*` paths or embedding a task ID in the branch name. Records `ownership_kind = "externally_provisioned"` and optional non-authoritative `external_ref` correlation metadata, initializes workbranch governance for the bound task, refreshes release surfaces, and returns structured JSON (`status`, `ownership_kind`, `task_id`, `agent_id`, `lease_generation`, `branch`, `repository_id`, `worktree_id`, `external_ref`, `worktree_path`, `can_work`, `blockers`, `required_actions`).
- **`decapod workspace detach` (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/workspace.rs`)**: Releases only the `externally_provisioned` custody binding (`detached`, `worktree_preserved: true`) without modifying or deleting the worktree directory, Git worktree registration, branch, or uncommitted files. Refuses `decapod_managed` worktrees (`WORKSPACE_DETACH_MANAGED_REFUSED`) and refuses detaching another actor's active exclusive lease (`AUTHORING_CHECKOUT_OCCUPIED`).
- **`WorkspaceStatus.ownership_kind` & supported vs. unsupported modes**: `decapod workspace status` reports `ownership_kind` (`"decapod_managed"` or `"externally_provisioned"`) for admitted checkouts and fails closed (`can_work: false`) for unattached external worktrees, symlink-aliased paths, detached HEAD, protected branches, and drifted branches. Supported modes: local-backend registered Git worktrees (worktree isolation, and container isolation when running inside a verified container meeting accepted `[custody].isolation`). Unsupported combinations: Cloud backend (`AUTHORING_PROFILE_UNSUPPORTED`), main repository checkout, protected refs, unregistered directories, symlink aliases, and unattached external worktrees.
- A delegated refusal from workspace attach leaves the binding and workspace lifecycle stream unchanged. The external adoption path in workspace ensure checks the grant for workspace ensure.

### Cloud enrollment and billing outcomes

Cloud repository enrollment accepts an explicit provider credential through the supported stdin input. A missing credential returns a repository-scoped signup link before submitting enrollment. Billing refusals retain typed outcomes for disabled overages, pending payment, and missing billing binding.

## Preserve Local authoring custody during writer contention

Workspace commands from nested directories resolve the registered checkout. Spec review retains the active checkout/task binding during contention and refuses stale acceptance receipts.

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- CLI/RPC/protocol surfaces (27): `assets/tools/laya-native/src/lib.rs`, `assets/tools/laya-native/src/main.rs`, `bindings/typescript/README.md`, `bindings/typescript/native/Cargo.lock`, `bindings/typescript/native/Cargo.toml`, `bindings/typescript/native/build.rs`, `bindings/typescript/native/src/lib.rs`, `bindings/typescript/package.json`, `bindings/typescript/src/index.ts`, `bindings/typescript/src/node-env.d.ts`, `bindings/typescript/test/client.test.ts`, `packages/pi-decapod/README.md`, `packages/pi-decapod/package.json`, `packages/pi-decapod/src/index.ts`, `packages/pi-decapod/test/pi_extension.test.ts`, `src/decapod/cli.rs`, (+11 more)
- Manifest authority path: `.decapod/managed/.manifest.json`
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `754d9c3ed631abf229b161d0a47a7a1d338e56d3034e7a943ea09107f6f6255a`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (297 files), `tests/` (313 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->
