## Load-Aware Preflight/Git Timeouts (#2901), Canonical Local Target Resolution (#2682) & Error Recovery Contracts (#2882, #2871)

- **Environment variables & fail-closed diagnostics (`#2901`, `src/decapod/core/validation_runtime/local_preflight.rs`, `src/decapod/core/entrypoint_integrity/history.rs`, `src/decapod/lib.rs`)**:
  - `DECAPOD_LOCAL_PREFLIGHT_FMT_TIMEOUT_SECS`: optional positive integer seconds for local `cargo fmt --all -- --check` preflight, clamped to `[5, 300]` seconds (default `120s`, or `240s` under ambient host/slot load; `0`/invalid falls back to bounded default).
  - `DECAPOD_GIT_CAT_FILE_TIMEOUT_SECS`: optional positive integer seconds for immutable `git cat-file` reads in entrypoint history and validation runtime, clamped to `[15, 300]` seconds (default `60s` host, `120s` container/VirtioFS/load; `0`/invalid falls back to bounded default).
  - Blocker & diagnostic markers: `LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD` (surfaced in `decapod validate --format json` `readiness.blockers[0].code`, distinct from `LOCAL_PREFLIGHT_FMT_FAILED` drift) and `ENTRYPOINT_COMMIT_DISCIPLINE: TIMEOUT_UNDER_LOAD: bounded Git <cmd> failed (TimedOut, ...)` (distinct from canonical template tampering).
  - Public slot helpers in `src/decapod/core/validate_slot.rs`: `current_process_holds_slot() -> bool` and `active_other_slot_count(slot_dir: &Path) -> usize`.
- **Canonical local target resolution contract (`#2682`, `src/decapod/core/workspace.rs`, `src/decapod/core/validation_runtime/repository_host.rs`, `src/decapod/core/validation_history.rs`)**:
  - Crate-internal `workspace::CanonicalLocalTargetResolution` and `workspace::resolve_canonical_local_target_oid(root, program, branch)`: resolves read-only to `refs/remotes/origin/<branch>` iff `is_ancestor(refs/heads/<branch>, refs/remotes/origin/<branch>)`; fails closed with `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT (<local_ahead_of_origin|diverged>)` naming both refs and OIDs when local is ahead or diverged.
- **Embedded agent error-recovery contract (`#2882`, `#2871`, `docs/agent/error-recovery.md`)**:
  - Embedded at compile time via `assets/build/compress_constitution.rs` (`decapod docs show error-recovery --source embedded`), distinguishing 2-step monotonic fixture-pin PRs (and `#2871` whole-package Go test overlay isolation) from genuine `#2818` Layer B transitions referencing `#2882`'s `--github-issue <N>` and Darkmatter Touch ID (WebAuthn) zero-CLI approval channels, plus recovery guidance for `LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD`, `TIMEOUT_UNDER_LOAD`, and `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT`.

## Sidecar Verification Lookup Parity (#2868) & `decapod memoria` Sidecar CLI Contracts (#2843)

- **Sidecar verification lookup surface (`#2868`, `src/decapod/core/validation_history.rs`, `tests/unit/core/validation_history_sidecar_tests.rs`)**:
  - `validation_history::lookup_for_target(root, store, sha, target)` and `validation_history::lookup_current_workunit(root, store, binding)` support `[state].backend = "sidecar"` over `refs/decapod/governance/verification` with zero `.decapod/data/decapod.db` dependency.
  - Typed disposition errors emitted when only disposed records match: `TARGET_SCOPED_PROOF_REVOKED`, `TARGET_SCOPED_PROOF_SUPERSEDED` (from `lookup_for_target`), and `WORKUNIT_PROOF_REVOKED`, `WORKUNIT_PROOF_SUPERSEDED` (from `lookup_current_workunit` / `current_workunit_proof`). `lookup` and `lookup_record` continue exposing retained historical receipts while completion applicability remains enforced by `check_sidecar_proof_applicable_for_completion`.
  - Unsupported hosted cloud backends (`[repo].backend = "darkmatter"` / `"cloud"`) continue failing closed with `VALIDATION_HISTORY_BACKEND_UNSUPPORTED`.
- **Sidecar-backed `decapod memoria` CLI JSON contracts (`#2843`, `src/decapod/core/memoria_cli.rs`, `src/decapod/core/sidecar_state.rs`, `tests/memoria_cli_integration.rs`)**:
  - Exports `SidecarStateRepo::list_advisory_entries_local(&self) -> Result<Vec<AdvisoryKnowledgeHit>, DecapodError>`.
  - On sidecar-backed repos (`[state].backend = "sidecar"`), `decapod memoria {init|status|remember|recall|search}` emit `mode: "sidecar_memoria"`, `physical_state_backend: "sidecar"`, `authoritative_writer: "SidecarMemoria"`, `stage: "SidecarAuthoritative"`, and `authority_plane: "advisory_memory"`.
  - `decapod memoria status` / `recall` / `search` report `knowledge_state` (`"missing_sidecar" | "empty" | "pending" | "inaccessible" | "stale" | "populated"`), `sync_state` (`"missing_sidecar" | "local_only" | "synced" | "inaccessible"`), `stale: bool`, `remote_error: Option<String>`, `pending_entry_count`, `active_entry_count`, `revoked_entry_count`, and `superseded_entry_count`, while creating zero `.decapod/data/decapod.db` SQLite files and keeping personal `--store` stores isolated.

## Scoped Containment & Recovery Interfaces (#2880)

- **Scoped containment & evidence-bound recovery surface (`src/decapod/core/action_admission/scoped_containment.rs`, re-exported via `decapod::core::action_admission`)**:
  - Schemas: `SCOPED_CONTAINMENT_SCHEMA` (`decapod.scoped-containment.v1`), `CONTAINMENT_READBACK_SCHEMA` (`decapod.containment-readback.v1`), `LOST_REPLY_RECONCILIATION_SCHEMA` (`decapod.lost-reply-reconciliation.v1`), `HELPER_FANOUT_CORRELATION_SCHEMA` (`decapod.helper-fanout-correlation.v1`), `COLD_RECOVERY_BUNDLE_SCHEMA` (`decapod.cold-recovery-bundle.v1`), `CONTAINMENT_QUALIFICATION_SCHEMA` (`decapod.containment-qualification.v1`).
  - Types: `ScopedDispositionKind`, `ScopedContainmentScope`, `RestrictionNarrowing`, `ScopedDispositionRecord`, `DispositionTransitionError`, `NonAuthorizingLifecycleEvent`, `WorkerLifecycleState`, `TransportDeliveryState`, `AdmittedEffectState`, `EvidenceQualificationStatus`, `ConfirmedObservationSnapshot`, `ContainmentReadback`, `InterruptStage`, `TargetEffectObservation`, `DurableOperationState`, `DelayedAcknowledgment`, `StaleAckRejection`, `LostReplyReconciliationAction`, `LostReplyReconciliationVerdict`, `HelperEffectDisposition`, `HelperFanOutTaskEntry`, `HelperFanOutReport`, `EvidenceRecordRef`, `ClassifiedEvidenceRef`, `ColdRecoveryBundle`, `QualificationOutcome`, `ContainmentQualificationCheck`, `ContainmentQualificationReport`.
  - Functions: `validate_restriction_non_enlargement`, `apply_scoped_disposition`, `resolve_effective_disposition`, `build_containment_readback`, `apply_delayed_acknowledgment`, `reconcile_lost_reply_before_replacement`, `correlate_helper_revision_fanout`, and `recover_for_cold_recipient`.

## Public qualification inventory (#2862)

In `docs/conformance` and `docs/research`, a non-null SHA-256 value is 64
lowercase hex digits. A null value leaves the identity unavailable. In the
outcome protocol, `identity_missing` maps a null field's name to its reason.
For session metrics, place `transcript.path` (logical .jsonl or .log name)
and `transcript.sha256` on the run. Hash the original raw file before any
redaction. A summary digest cannot identify a raw transcript.

## Agent-Initiated Authenticated Checkout & Durable Recovery Interfaces

- **CLI subcommands under `decapod marketplace` (`src/decapod/cli.rs::MarketplaceCommand`, `src/decapod/lib.rs::run_marketplace_command`)**:
  - `decapod marketplace offer --kind <pro|paid_plugin|service_quote> --item <ID> --scope <SCOPE> [--repo-seats <N>] [--version <VER>] [--organization-id <ORG>] [--format json|text]` — requests an authoritative principal-bound `CheckoutOffer` (`decapod.checkout-offer.v1`) and renders explicit confirmation terms.
  - `decapod marketplace checkout --kind <pro|paid_plugin|service_quote> --item <ID> --scope <SCOPE> [--repo-seats <N>] [--version <VER>] [--organization-id <ORG>] [--confirm-offer-id <ID> --confirm-offer-digest <SHA256> --confirm-amount-minor <AMT> --confirm-currency <CUR> | --decline] [--headless] [--format json|text]` — initiates or idempotently resumes ONE durable checkout handoff (`decapod.checkout-operation.v1`); declining or omitting explicit confirmation flags produces zero checkout and zero purchase.
  - `decapod marketplace checkout-status --operation-ref <OP_REF> [--format json|text]` — resumes in a fresh process using the opaque `operation_ref` and verifies authenticated provider-backed state (`decapod.checkout-status.v1`).
  - `decapod marketplace checkout-ops [--format json|text]` — lists locally persisted opaque `LocalCheckoutOperationRecord` entries (strictly outside Git, zero continuation URLs, auth tokens, or card data).
- **Public Rust API (`src/decapod/core/marketplace.rs`, `src/decapod/core/cloud_admin.rs`)**:
  - Schemas & constants: `MARKETPLACE_CHECKOUT_OFFER_SCHEMA`, `MARKETPLACE_CHECKOUT_OPERATION_SCHEMA`, `MARKETPLACE_CHECKOUT_STATUS_SCHEMA`, `MAX_HEADLESS_HANDOFF_TTL_SECS`.
  - Types: `CheckoutItemKind`, `CheckoutOfferRequest`, `CheckoutDiscount`, `CheckoutTaxDisclosure`, `CheckoutQuoteApprovalState`, `CheckoutOffer`, `HumanConfirmationDecision`, `CheckoutOperationState`, `LocalCheckoutOperationRecord`, `CheckoutHandoffTelemetrySummary`, `CheckoutInitiationOutcome`, `ProAllocationEvidence`, `PaidPluginEntitlementEvidence`, `ServicePaymentEvidence`, `CheckoutStatusReport`.
  - Methods & validators: `cloud_admin::validate_checkout_continuation_url`, `MarketplaceClient::{request_checkout_offer, initiate_checkout, verify_checkout_operation, list_checkout_operations, load_checkout_operation}`.
  - Verified end-to-end against a loopback mock HTTP server in `tests/marketplace_agent_checkout.rs` and unit-tested in `core::cloud_admin::tests::checkout_continuation_url_accepts_verified_https_providers_including_g_pay_and_rejects_placeholders`.

## Formal Factory Public Kernel Contracts (#2661, #2589, #2588, #2578, #2868)

- **Intent Alignment Assessment (`#2661`, `src/decapod/core/trajectory.rs`, `tests/unit/core/trajectory_tests.rs`)**:
  - Constants & schema support: `TRAJECTORY_SCHEMA_VERSION = "1.2.0"`, `LEGACY_TRAJECTORY_SCHEMA_V1_1_0 = "1.1.0"`, `LEGACY_TRAJECTORY_SCHEMA_VERSION = "1.0.0"`, `is_supported_trajectory_schema(&str) -> bool`.
  - Types & functions: `TrajectoryVerdict::{Supported, Caution, Unsupported, Unassessed}`, `IntentCriterionOutcome::{Preserved, Contradicted, Unproven}`, `AlignmentEvidenceKind::{Independent, MakerSelfTest, TextSimilarityOrSummary}`, `IntentCriterionAssessment`, `IntentAlignmentAssessment`, `current_accepted_source_revision(&TrajectoryArtifact) -> String`, `interpretation_digest(&str) -> String`.
  - Write/mutation upgrades: `write_trajectory`, `append_instruction`, and `merge_trajectory_section` (when `derived_intent`, `original_intent`, or `intent_alignment_assessment` changes) upgrade legacy `1.0.0`/`1.1.0` trajectories to `1.2.0`, require non-empty `required_obligations`, and require qualified independent evidence for both `Preserved` and `Contradicted` criteria.
  - Verified by `core::trajectory::tests::issue_2661_*` and `core::governance_document::merge_reconcile::instruction_merge_tests::issue_2661_round3_regressions`.
- **Stagnation Stability, 5-Check Transition Decision Engine, Pending Deadline & Durable Traces (`#2589`, `src/decapod/core/obligation_ledger.rs`, `src/decapod/core/governed_transition.rs`, `src/decapod/core/sidecar_state.rs`)**:
  - Obligation ledger: `StagnationObservation::from_derived_ledger(task_id: impl Into<String>, head_commit: impl Into<String>, ledger: &DerivedObligationLedger, agent_proposal_prose: impl Into<String>, now_epoch: i64, provider_wait: Option<ProviderWaitState>) -> Self`; `StagnationTracker::governed_fingerprint` hashes `task_id`, `head_commit`, `ledger_fingerprint`, `satisfied`, `unresolved_ids`, and `evidence_digests`.
  - Transition decision & pending attempt types: `NeedsCheck::{Yes, Missing, Stale}`, `ScopeCheck::{Yes, OutOfScope, Unknown}`, `GrantCheck::{Yes, MissingGrant, Unknown}`, `RecordCheck::{Yes, ReconciliationPending, Failed, Unknown}`, `EvalVerdict::{Pass, RecoverableMismatch, Pending, Stale, Failed, Unknown}`, `TransitionAction::{Stop, Reconcile, AskOwner, AskHolder, Gather, Repair, Advance}`, `TransitionDecisionInput`, `TransitionDecision`, `decide_governed_transition(&TransitionDecisionInput) -> TransitionDecision`, `AttemptTerminalOutcome::{Pending, Completed, Stopped}`, `PendingAttempt::{new, handle_duplicate_wakeup, reconcile_at_clock, receive_success_event, can_retry, record_readback_confirmed(&mut self, readback_evidence_hash: &str) -> bool}` (with `readback_evidence_hash: Option<String>`).
  - Durable trace recording & sidecar stream: `TransitionTrace::with_attempt_details`, `transition_trace_digest(&TransitionTrace) -> Result<String, DecapodError>`, `transition_event_id(&TransitionTrace) -> Result<String, DecapodError>`, `TransitionRecordOutcome::{Recorded, ReconciliationPending}`, `record_transition`, `record_transition_durable`, `read_transition_traces`, and `SidecarStateRepo::{append_transition_trace_event, list_transition_trace_events_local, list_transition_trace_events}`.
  - Verified by `tests/obligation_ledger_tests.rs` and `core::governed_transition::tests::issue_2589_*` (plus `issue_2578_and_2589_round3_regressions` and `issue_2578_and_2589_round4_regressions`).
- **Effect-Boundary Scope Freeze (`#2588`, `src/decapod/core/trajectory/execution.rs`, re-exported in `src/decapod/core/trajectory.rs`, `tests/unit/core/execution_checkpoint_tests.rs`)**:
  - Types & functions: `AcceptedConstraint`, `AcceptedWorkScope`, `LiveDelegationGrant`, `EffectRecordState::{Recorded, PreDispatchAppendFailed, PostDispatchAckLostAwaitingReadback, StaleRecord}`, `EffectBoundaryRequest`, `EffectBoundaryAction::{Allow, RouteMissingPermissionToHolder, WithholdOutOfScopeWork, WithholdBothScopeAndPermission, WithholdReconciliationPending, RequireReadbackBeforeRetry, WithholdMissingOrStaleDependency}`, `EffectBoundaryDecision`, `ScopeEditProposal` (with `removed_forbidden_paths`), `adopt_scope_edit(&AcceptedWorkScope, &ScopeEditProposal, &str) -> Result<(AcceptedWorkScope, Vec<String>), DecapodError>`, and `evaluate_effect_boundary(root: &Path, run_id: &str, checkpoint_id: &str, request: &EffectBoundaryRequest) -> EffectBoundaryDecision`.
  - Verified by `core::trajectory::execution::tests::issue_2588_*` (including `issue_2588_adversarial_round2_regressions`, `issue_2588_round3_regressions`, and `issue_2588_round4_regressions`).
- **Verifier Independence Qualification (`#2578`, `src/decapod/core/governed_transition.rs`)**:
  - Types & functions: `FrozenIndependencePolicy`, `ArtifactAttribution`, `ClaimAttributionSet`, `EvaluatorDelegation`, `RecordedIndependentVerdict::{record_blinded, disclose_post_verdict_summary}`, `IndependentQualificationResult`, `qualify_claim_independence`, and `affected_evidence_on_input_change`.
  - Verified by `core::governed_transition::tests::issue_2578_*` (including `issue_2578_adversarial_round2_regressions`, `issue_2578_and_2589_round3_regressions`, and `issue_2578_and_2589_round4_regressions`).
- **Sidecar Verification History Target/Workunit Lookups (`#2868`, `src/decapod/core/validation_history.rs`)**:
  - `validation_history::{lookup_for_target, lookup_current_workunit, current_workunit_proof}` read `refs/decapod/governance/verification` in sidecar mode with `Revoked` > `Superseded` > `TARGET_SCOPED_PROOF_REJECTED` priority, `requirement_binding` validation, and `VALIDATION_HISTORY_UNAVAILABLE` signaling; crate-internal `ReleaseExemptionPolicy`, `ReleaseTransitionClaim`, `TargetVerificationStatus::{Verified, AuthorizedExemption, Missing, Revoked, Superseded, DemonstratedFailed, Unavailable}`, and `evaluate_target_verification_status` verify target-scoped credit and Git-verified release exemptions (requiring exact normalized `claim.changed_paths == git diff --name-only base..sha`).
  - Verified by `core::validation_history::tests::issue_2868_*` (including `issue_2868_adversarial_round2_regressions` and `issue_2868_round3_regressions`) and `workunit_observation_tests`.
- **Follow-up CLI/harness boundary**: The standalone Ring-0 evaluators (`evaluate_effect_boundary`, `decide_governed_transition`, `PendingAttempt`, `qualify_claim_independence`, `evaluate_target_verification_status`) expose library contracts verified by unit tests; interactive CLI subcommands and harness runner wiring remain follow-up work.

## Workflow Digest Contracts (#2642, #2849, #2879)

- **Activated live workflow digests (`.github/workflows/ci.yml`, `.github/workflows/release.yml`, `.decapod/config.toml`)**:
  - `.github/workflows/ci.yml` = `readiness_profile::DOCKER_TIMEOUT_WORKFLOW_DIGEST` (`sha256:556fd659f9e3da7f18b83b82f2f38889545e72d937fcea28f647104be58548b1`).
  - `.github/workflows/release.yml` = `readiness_profile::RELEASE_CLI_PARITY_WORKFLOW_DIGEST` (`sha256:4a573ff0e848cd659d5a7136e7efb3d2f869a5eeaf9c7d49e987e9b2de1e85cc`), byte-identical to `tests/fixtures/release-cli-parity-2849.yml`.
  - `[proof.required_profile].reviewed_sources_digest` = `sha256:11be12fc7574cd3506f7db722078b51257a260fd96b885205963187d52db4d9d`.
- **Admitted Step-1 draft-gated release workflow digest (`src/decapod/core/readiness_profile.rs`, `tests/fixtures/release-draft-gated-2879.yml`)**:
  - `pub(crate) const DRAFT_GATED_RELEASE_WORKFLOW_DIGEST: &str = "sha256:4fc3154ca0e1a49f21b4ccc9b2d63002ae5f0763903acb1ffeca8313d9d386da";`
  - Path-bound exclusively to `.github/workflows/release.yml` in `reviewed_next_hop_workflow_digests()` and paired strictly with `.github/workflows/release-images.yml` in `SourceInventory::validate_release_workflow_pair()`.
  - Staged `host` error contracts in `tests/fixtures/release-draft-gated-2879.yml`: `RELEASE_ARTIFACTS_EMPTY`, `RELEASE_ARTIFACTS_INCOMPLETE`, and `RELEASE_ASSETS_NOT_VERIFIED`; `.github/release.toml` stays unchanged in Step 1 until Step 2 atomically enables `git_release_draft = true` and promotes the fixture.
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`

## Professional Defaults CLI, RPC, Config & Workunit Continuation Surfaces (`#1981`, `#1982`, `#1983`, `#1367`)

- **CLI (`src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  - `decapod infer orientation [--intent <TEXT>] [--task-id <ID>] [--clarification <TEXT>...] [--affected-path <PATH>...]`: emits `OrientationPacket` with `original_request`, full `derived_duties`, `duty_summary`, and `delivery_endpoint`.
  - `decapod govern plan init ... [--original-request <TEXT>] [--clarification <TEXT>...] [--affected-path <PATH>...] [--derive-duties]` and new `PlanCommand` subcommands: `derive-duties`, `refine-duty`, `verify-coverage`, and `advance-delivery`.
- **RPC & Workunit readback (`src/decapod/core/rpc.rs`, `src/decapod/core/workunit.rs`)**:
  - `context.resolve` (`GovernedPlanContext`) and `decapod govern workunit status --task-id <ID>` (`WorkUnitJournalStatus`) emit full `derived_duties` (untruncated when `>5`), `duty_summary`, `delivery_endpoint`, and `delivery_phase`.
- **Configuration & docs (`src/decapod/cli.rs`, `docs/agent/{config-schema,repository-readiness}.md`)**:
  - `[governance].require_human_pr_review` defaults to `false`. In an accepted PR workflow, `PullRequestThenMerge` permits agent completion after exact validation, green checks and confirmation of all applicable forge reviews. A verified empty set satisfies the forge review condition. A missing response does not. Explicit human review selects `PullRequest` even when legacy `standing_pr_merge` or direct `main_merge` is enabled. Unverified policy blocks merge without inventing a human decision (#2783).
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

## Expose bounded read-only claim health inspection

Use `decapod govern health inspect --id <id>` for JSON inspection, and `decapod govern health list --kind <kind> --limit <count> --after <id>` for a bounded ID-ordered page. Exact IDs take precedence over aliases. The response reports exact applicable proof references, freshness and typed missingness.

## Publication grant readiness

Full workbranch validation reports the denied candidate path through PUBLICATION_GRANT_BLOCKED and retains the observed test result. Workspace publication checks the current grant against the exact candidate before delivery.

## Materiality-driven spec review & scoped runbook capsule interfaces (#2217)

- **`SpecReview` & `decapod govern plan review-spec` (`src/decapod/plan_governance.rs`)**: Extends `REVIEWABLE_LIVING_SPECS` with `.decapod/managed/specs/OPERATIONS.md` (`OPERATIONAL_REVIEW_SPEC`), adds backward-compatible `#[serde(default, skip_serializing_if = "Option::is_none")] reviewed_diff_fingerprint: Option<String>` to `SpecReview`, enforces `is_substantive_spec_review_reason` on `unchanged-with-reason` (`SPEC_REVIEW_REASON_INSUFFICIENT`), and validates diff-fingerprint currency on `resolve-spec-review`.
- **Unified materiality evaluator & typed errors (`src/decapod/core/project_specs.rs`)**: Exposes `verify_spec_materiality_or_reviewed_attestation(repo_root, base_ref, head_ref)`, `verify_publication_spec_reviews`, `compute_diff_fingerprint`, `detect_materiality_contradictions`, `required_review_specs_for_paths`, and `is_substantive_spec_review_reason`. Emits `FINGERPRINT_ONLY_SPECS` / `REMOTE_FINGERPRINT_ONLY_SPECS` on unreviewed/cosmetic edits, `STALE_SPEC_REVIEW` on post-review code edits or base movement, `SPEC_MATERIALITY_CONTRADICTION` on falsified `unchanged-with-reason` over contract-bearing diffs without resolved human `decision_ref`, and `authored_spec_review_attested` in `intent_reconcile::ChangeImpactReport` when fresh valid reviews exist.
- **Scoped runbook & living-spec capsule queries (`context.capsule.query`, `decapod govern capsule query`)**: Extends `context_capsule::validate_scope` and `capsule_policy::resolve_capsule_policy` (admitted in `medium`, `high`, and `critical` default tiers; denied in `low` and custom overrides that omit them) to accept `operations`, `runbooks` (mapped to `.decapod/managed/specs/OPERATIONS.md`), and `specs` (all canonical living specs). Returned capsules bind `spec_input_hash`, `repo_signal_fingerprint`, `sources[].{path, section}`, bounded generated-block-free `snippets[]`, and `selection.selected[]` provenance (`authority: "authored_repository_context"`, `binding: "advisory"`, `source_layer: "authored_repository_operational_context" | "authored_repository_spec_context"`, `source_hash` = `material_body_hash`, `fragment_hash` = `section_hash`) within `MAX_CONTEXT_BYTES` / `MAX_CONTEXT_ENVELOPE_BYTES` without altering `core|interfaces|plugins` canonical hashes.

## Qualified native Rust library embedding contract (#2214)

- **Additive Rust crate API (`src/decapod/core/library_seam.rs`, re-exported at crate root `src/decapod/lib.rs`)**:
  - Preserves existing `LibraryRpcRequest`, `execute_library_rpc`, `evaluate_prompt_library`, `library_version`, and `validate_darkmatter_snapshot_library` with full backward compatibility.
  - `discover_project_library(cwd: &Path) -> Result<LibraryProjectDiscovery, DecapodError>`: strictly read-only repository-bounded discovery writing zero bytes and classifying `LibraryProjectState::{Uninitialized, ManagedCompatible, StaleOrIncompatible, Untrusted, ReadOnly, CloudAuthRequired}` alongside detected version, backend, generated entrypoints, writability, trust reasons, and actionable recovery.
  - `initialize_project_library(req: LibraryInitRequest, cancelled: Option<&AtomicBool>) -> Result<LibraryInitReport, DecapodError>`: delegates to canonical `init` with quiet library verbosity, explicit Local-only default (`allow_cloud_backend: false`), `opt_out` (`INIT_OPT_OUT`) / `dry_run` / read-only (`INIT_READ_ONLY_REFUSED`) / untrusted (`INIT_UNTRUSTED_TARGET`) refusal, authored instruction/config preservation, database schema bootstrap (`subsystems::initialize_all_dbs`), and concurrent first-use serialization.
  - `acquire_session_library(cwd: &Path, agent_id: &str, supplied_password: Option<&str>, cancelled: Option<&AtomicBool>) -> Result<LibrarySessionReceipt, DecapodError>`: acquires or validates a caller-scoped Local session without touching `SESSION_P_VAL` or process env, redacting `session_password` in `Debug` output and failing closed (`INVALID_SESSION`, `CLOUD_AUTH_REQUIRED`, `READ_ONLY_PROJECT`, `UNTRUSTED_PROJECT`).
  - `negotiate_library_compatibility(host_contract: &LibraryHostContract) -> LibraryCompatibilityVerdict`: deterministic, read-only semver range + `interop_profile_version` + operation-level (`LibraryOperationSupport`) and profile-level (`LibraryProfileSupport`) qualification matrix with migration and rollback guidance; descriptive only and never grants authority.
- **Complete `Intent, Custody, Trajectory, Proof` RPC catalog (`src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**:
  - Registers `todo.add` (`TodoAddParams`, mutating, session-required), `todo.done` (`TodoDoneParams`, mutating, session-required), and `todo.list` (`TodoListParams`, read-only, session-optional) in `rpc_catalog!` / `RPC_OPS` / `static_capabilities()` alongside `todo.claim`, `agent.init`, `workspace.{status,ensure,publish}`, `context.resolve`, `validate.run`, `interop.{manifest,negotiate,drift.check}`, and `observe.{specs,workspace,timeline}` while maintaining zero dispatcher-vs-manifest-vs-session-guard drift.
- **Standalone Rust host reference (`examples/embedded_host.rs`)**: Compiles via `cargo build --example embedded_host` and demonstrates discovery, one-time Local initialization, caller-isolated session acquisition, task custody, isolated worktree creation, context resolution, observation, validation, and cold continuation by a second caller with zero `decapod` binary on `PATH` and zero daemon.

## Authoritative Cloud security evidence interface (#2179)

- **Backend-aware security readiness contract (`src/decapod/core/action_admission.rs`)**: `verify_security_readiness_for_candidate` selects the Local SQLite reader (`load_local_security_evidence`, `evidence_source = Some("local_sqlite")`) for Local checkouts and the Cloud receipt stream reader (`load_cloud_security_evidence`, `evidence_source = Some("cloud_receipt_stream")` or `Some("cloud_unavailable")`) for Cloud checkouts, including Local-to-Cloud cutover worktrees with a retained inactive `.decapod/data/decapod.db`.
- **Cloud transport & typed payload schema (`src/decapod/core/dactyl.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/action_admission.rs`)**: `cloud_client::connect_existing_read_only` establishes a non-interactive read-only `CloudConnector` and `StorageContext` (never launching browser onboarding or opening Local SQLite). `DactylBridge::from_connector_and_context` exposes `stream_action_receipts`, `append_action_receipt`, and `reconcile_action_receipt` over Dactyl's `dactyl_receipt_stream_v1` / `/cloud-receipt-stream` endpoints with bounded cursor pagination (`action_receipt_stream_id(org_id, repo_id)`). `CloudSecurityEvidencePayload` (`CLOUD_SECURITY_EVIDENCE_SCHEMA = "decapod.cloud-security-evidence.v1"`) encodes `ActionAdmission`, `ExecutionClaim`, `ExecutionWitness`, `ReconcileReceipt`, and `FlowTaint` inside hash-chained `ActionReceiptEnvelope.payload` alongside `compute_kernel_execution_witness_digest`.
- **Fail-closed refusal semantics**: When required Cloud action evidence cannot be loaded or fails hash-chain/cursor validation, `verify_security_readiness_for_candidate` sets `cloud_evidence_unavailable = true` and emits `SECURITY_CLOUD_EVIDENCE_UNAVAILABLE` without touching retained Local SQLite or manufacturing positive proof. Under cooperative profiles, policy anti-downgrade, adverse Cloud receipts (`SECURITY_ADVERSE_RECEIPT`), and unresolved Cloud receipts (`SECURITY_UNRECONCILED_EXECUTION`) remain enforced while unavailable Cloud evidence is reported explicitly in `SecurityReadinessReport`.

## Linux setup proof artifacts

Native publication reports the archive member, declared size kind, byte count, and limit in its existing `SNAPSHOT_NOT_READY` blocker detail. Archive decoding remains bounded and checks the exact provider artifact.

## Host signer stream framing

The host signer reads each Unix connection in blocking mode before decoding the newline-framed request. The accepted socket uses a 15-second read and write idle timeout. The listener continues nonblocking polling. Each framed request passes the existing signer or Cloud relay admission checks.

## Release-bound semantic inventory & Local/Cloud carrier contracts (#2277 Phase 1)

- **Additive contract surface (`docs/datastore-v2/logical_contract_v1.json`)**: Preserves backward compatibility for all `decapod.logical-storage-inventory.v1` top-level and per-table DDL fields while adding `abi_version`, `storage_format_version`, `storage_min_reader_version`, `storage_min_writer_version`, `schema_versions`, `inventory_digest`, `qualification_boundary`, `coordinate_systems`, `sqlite_triggers`, per-table `without_rowid` + `bootstrap` + `semantic` entity descriptors (stable `entity_kind`, `scope_kind`, `key_columns`, `authority_class`, `field_authority_overrides`, `codec`, `temporal_and_revision_coordinates`, `visibility_and_redaction_policy`, `supported_read_operations`), `graph_model`, `relationships`, `non_db_artifacts_and_exclusions`, `canonical_relationship_paths`, and `local_cloud_coverage_matrix`.
- **Canonical Local datastore carrier in `src/decapod/core/cloud_parity_matrix.rs`**: Replaces stale `.decapod/data/todo.db` carrier strings on `workspace.custody.bind` and `todo.lease.lifecycle` with `.decapod/data/decapod.db`, matching the single-SQLite runtime and cross-checked directly against `logical_contract_v1.json["local_cloud_coverage_matrix"]` without claiming blanket Local/Cloud parity.
- **Read-only inspection parity**: Maps each logical entity to its supported read surfaces (`observe.{specs,timeline,workspace,validation_plan,pr_manifest,context_provenance,telemetry}`, `todo.{list,get}`, `events.query`, `data.database.inspect` / `core::storage_inventory::inspect`) or `specified_unsupported` for internal receipt/compaction tables.

### Local validation scope in native RPC

A successful `validate.run` returns the verified Local scope as
`repository_local_readiness` or `repository_local_git_readiness`. These
scopes prove the accepted repository contract and return
`publication_ready: false`. The same Local scope appears in the direct
CLI validation report.

## Autonomous repository contract transition interfaces (#2294, #1949)

- **Removed CLI surface:** `decapod govern policy request` (`PolicyCommand::Request` and `request_local_transition_approval_in_workspace` in `src/decapod/plugins/policy.rs`) and `src/decapod/core/local_approval.rs` are removed.
- **Transition adjudication surface (`src/decapod/core/repository_profile.rs`):** Exposes `pub enum TransitionExecutionMode { BaseVerifierIntact, DualRootRequired { base_verifier_paths, overlay_package_json_scripts } }` and `verify_accepted_transition_mode(...)` (wrapped by `verify_accepted_transition(...)`).
- **Dual-root execution and guidance surface (`src/decapod/core/validation_runtime.rs`, `src/decapod/core/native_proof/snapshot.rs`):** `CurrentProject::dual_root_verification` (`Option<DualRootBaseVerification>`) drives `execute_dual_root_base_verifiers` and `overlay_accepted_base_verifiers`, emitting blocker code `ACCEPTED_BASE_VERIFIER_FAILED` and `ValidationGuidance::for_repository_contract_repair()` (`next_action: "repair_repository_contract_and_revalidate"`) instead of human-ceremony prompts.
- **RPC, recovery, and projection surfaces (`src/decapod/core/rpc.rs`, `src/decapod/core/recovery_plan.rs`, `src/decapod/core/projection.rs`):** `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` and `ACCEPTED_BASE_VERIFIER_FAILED` classify as autonomously repairable contract/validation failures rather than `AuthorityRequired` / `MissingHumanAuthority` blocks.

### Effective Local checkout custody horizon (#2083)

- `src/decapod/core/workspace_diagnostic.rs::local_custody_horizon` computes the effective usable deadline for an authenticated, registered, admitted isolated Local checkout as `min(session.expires_at_epoch_secs, task.lease_expires_at)` and reports `observed_at_epoch_secs`, `expires_at_epoch_secs`, `remaining_seconds`, `limiting_deadline` (`"session"`, `"session_and_task_lease"`, or `"task_lease"`), `session_expires_at_epoch_secs`, `task_lease_expires_at_epoch_secs`, and `source` (`"authenticated_local_checkout_session_and_canonical_task_lease"`).
- `decapod workspace diagnose --json` exposes this object at `active_todo.usable_horizon` (or `null` when unauthenticated, expired, or outside an admitted isolated checkout).
- `src/decapod/core/todo.rs::attach_local_usable_horizon` attaches `result.usable_horizon` to Local `decapod todo claim`, `decapod todo renew`, and `decapod todo renew --heartbeat` JSON responses inside admitted isolated workspaces so callers immediately observe when checkout session expiry precedes a longer task lease.
- `src/decapod/lib.rs::validation_session_budget_advisory` emits `VALIDATION_SESSION_TTL_LOW:` on `stderr` with `decapod session renew` guidance when session TTL is shorter than the validation budget, and `src/decapod/plugins/verify.rs::is_non_blocking_advisory_line` filters `VALIDATION_SESSION_TTL_LOW:` alongside `VALIDATION_LEASE_TTL_LOW:` so `qa verify` never misclassifies session TTL advisories as failure blockers.

## Reflexive self-modification adjudication & blocker contracts (#2043)

- **Rust library surface (`decapod::core::reflexive_assurance`)**: Exposes schema `decapod.reflexive-assurance.v1` with typed inputs and verdicts: `IndependentPreChangeReference` (`is_complete`, `provenance_digest`), `ReflexiveSurfaceClass`, `ReflexiveTouchedSurface`, `classify_reflexive_surfaces`, `CriterionProvenanceSource`, `VerifierOrigin`, `ProofOrigin`, `ReflexiveAdjudicationStatus` (`admissible`, `rejected`, `unresolved_blocked`), `ReflexiveAdjudicationInput`, `ReflexiveAdjudicationVerdict`, `adjudicate_reflexive_change`, `IndependentAcceptanceWitness`, `AtomicPromotionRecord`, `AtomicPromotionState` (`new`, `current_reference`, `current_epoch`, `history`, `promote_accepted_candidate`), and `evaluate_reflexive_four_question_audit`.
- **Typed blocker codes (`ValidationReport::blockers` & `src/decapod/plugins/verify.rs`)**: `REFLEXIVE_REFERENCE_MISSING`, `REFLEXIVE_SELF_AUTHORED_PROOF_SUBSTITUTION`, `REFLEXIVE_WEAKENED_CRITERIA`, `REFLEXIVE_PROVENANCE_MISMATCH`, `REFLEXIVE_CUSTODY_REVOKED_OR_EXPIRED`, `REFLEXIVE_STALE_OR_REPLAYED_EVIDENCE`, `REFLEXIVE_VERIFIER_SELECTION_MANIPULATION`, and `REFLEXIVE_IN_FLIGHT_SELF_PROMOTION`. Missing independent pre-change references surface as `REFLEXIVE_REFERENCE_MISSING` (`UnresolvedBlocked`, exit code `1`) rather than generic `READINESS_BLOCKED` or silent pass.
- **Qualification suites**: Executable positive and adversarial negative controls live in existing cataloged test files `tests/consumer_readiness.rs` (`reflexive_2043_*`) and `tests/policy_self_authorization_1776.rs` (`reflexive_2043_*`) plus unit tests in `src/decapod/core/reflexive_assurance.rs`.

`setup laya` supports cache-directory, runtime, CPU companion, offline and
update-check options. In project config, `[laya] mode = "advisory"` uses the
reviewed manifest and emits typed `unavailable`, `not_run`, or `stale`
dispositions where applicable. The deterministic proof result remains the
publication input. `init --laya-decisions=true` selects required mode and
`--laya-decisions=false` selects disabled mode. Omission preserves current Laya
settings and opaque user extension tables. Only `[laya]` has model-policy
semantics. No retired model configuration or receipt type is an API alias.

## Darkmatter repository backend (#2397)

New hosted configurations serialize `[repo].backend` as `"darkmatter"`. Both `--backend darkmatter` and `--backend cloud` are valid. `DECAPOD_INIT_BACKEND` follows the same spelling rules. Upgrade older readers before migrating a shared config. The CLI also accepts `darkmatter` as an alias of the `cloud` command.

## Scheduled documentation drift report (#2073)

The prospective report distinguishes `no_drift`, `recovery_required`, and
`verified_pr`. A recovery report retains the patch for application from the
reported accepted base. A matching PR must come from the same repository and
cover the same generated docs changes at the reported base and head. The
reporter uses read-only GitHub access and preserves remote branch history.

## Constitution Sync release-replacement workflow (#2080)

The reviewed Constitution Sync replacement workflow captures the exact prior
release in its step output. It supplies the new release's verified parent,
head and checkout tree to the existing schema check. The workflow digest is
bound to Constitution Sync and the existing required catalog.

## Canonical Darkmatter browser destinations for Cloud enrollment, account, and billing (#2393)

- **Canonical browser destination contract (`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_mfa.rs`)**: Defines `CLOUD_DARKMATTER_URL = "https://decapodlabs.ai/darkmatter/"` and `darkmatter_destination_url(repo_slug, step)` as the single RFC 3986-encoded browser URL producer, aliasing `CLOUD_PRICING_URL`, `CLOUD_SIGNUP_URL`, and `CLOUD_MFA_SETUP_URL` to `CLOUD_DARKMATTER_URL`. `pricing_enrollment_url`, `signup_enrollment_url`, and `mfa_handoff_url` emit `https://decapodlabs.ai/darkmatter/` (with validated `?repo=...` and/or `?step=mfa&repo=...` parameters) rather than retired `/pricing`, `/signup`, or `/admin` paths.
- **Released-client & protocol compatibility**: Preserves `https://api.decapodlabs.ai`, first-party CLI OAuth callback/exchange routes, sender-bound DPoP sessions, zero-SQLite Cloud isolation, and `validate_mfa_handoff_url` acceptance of legacy `/signup/` handoff URLs alongside canonical `/darkmatter/` URLs. Decapod Local remains account-free and unchanged.
- **CLI wording, book navigation & regression enforcement (`src/decapod/onboarding.rs`, `src/decapod/lib.rs`, `docs/book/src/*`, `docs/book/theme/index.hbs`, `tests/doc_alignment.rs`)**: Updates active onboarding notes and all customer-facing book pages to link `https://decapodlabs.ai/darkmatter/` (confirmed live `HTTP/2 200`, noting reachability is distinct from authenticated/paid access), clarifies that existing authorized contributors reuse their identity without a new signup or purchase, and adds regression assertions forbidding retired `/pricing`, `/signup`, and `/admin` links in new producers and docs.

## Source-Led Provenance Tracing via `observe.evidence_ref` (#2394)

- **Additive extension on existing read contract (`src/decapod/core/observability_projections/source_provenance.rs`, `evidence_ref.rs`, `server.rs`, `cli.rs`, `lib.rs`)**: Extends `EvidenceRefQuery` with optional `source_trace: Option<SourceProvenanceQuery>`, `EvidenceRefProjection` with optional `source_provenance: Option<SourceProvenanceProjection>` (`schema_version = "decapod.observe-source-provenance.v1"`), `decapod observe evidence-ref` with `--source-commit`, `--source-path`, `--source-content-sha256`, `--source-line-start`, `--source-line-end`, `--cursor`, and `--max-commits-scanned`, and loopback HTTP `GET /observe/v1/evidence-ref` with the same query parameters — requiring no task IDs, no new database, and no change to `ALLOWLISTED_OBSERVE_RPC_OPS`.
- **Fail-closed selector & non-attribution invariants**: Requires a full 40/64-char immutable hex commit OID (`SOURCE_PROVENANCE_IMMUTABLE_COMMIT_REQUIRED`) and an exact normalized repo-relative file path free of traversal, Git pathspec magic, or secret paths (`SOURCE_PROVENANCE_INVALID_PATH`, `SOURCE_PROVENANCE_SECRET_PATH_DENIED`). Walks history strictly with `git log --no-renames` anchored at `<commit>`, so later path reuse or identical bytes copied to another path never inherit attribution. Never discloses raw file contents (`discloses_file_contents = false`) and preserves byte-identical local files/SQLite/WAL/SHM (`read_only = true`, `authoritative = false`).
- **Role, granularity, link-class, applicability & pagination contracts**: Separates `author`, `committer`, `executor`, and `custody_holder` in `ActorRoleAttribution`; distinguishes `Explicit` links from `Candidate` links with explicit `basis` and `observation_scope`; reports `line_granularity_supported = false` (`granularity = "file_level_only"`) honestly; separates `historical_proof_passed` from `superseded_by_current_head`, `policy_changed_since_revision`, and `grants_current_readiness = false`; and supports bounded deterministic pagination with `observation_watermark` restart detection (`SOURCE_PROVENANCE_OBSERVATION_CHANGED`).

### Pinned Rust host rollout and rollback

The host negotiates the independently reviewed kernel range, operations, and
profiles before repository effects. Read-only project discovery checks the
repository separately. Recovering an older host for a migrated store requires
compatibility with the resulting state or restoration of a consistent
pre-upgrade repository and store snapshot. The interoperability guide records
the pinned Rust example, release evidence, and the scope of the Local proof.

## Cloud sign-in priority in workspace status

Workspace status returns cloud_auth_required as the first blocker for a signed-out Cloud checkout. Its first required action is Cloud sign-in. The protected branch blocker remains available with follow-on worktree guidance.

## Evaluation verdict, aggregate, and required gate schema contracts (#2415)

- **`EvalVerdict` (`schema_version = "2.0.0"`, `src/decapod/plugins/eval.rs`)**: Persists `judge_outcome` (`judged` | `judge_timeout` | `malformed_input` | `pending_judgment` | `unavailable_evidence`), `plan_id`, `variant`, `task_ref`, `attempt_index`, `judge_attempt`, `supersedes_verdict_id`, `timeout_ms`, `observed_delay_ms`, `failure_code`, and `failure_reason`, archiving immutable history entries under `.decapod/data/eval/verdicts/history/{run_id}__attempt_{judge_attempt}.json`.
- **`EvalAggregate` & `VariantEvalSummary` (`schema_version = "2.0.0"`)**: Exposes complete per-variant coverage (`baseline_summary`, `candidate_summary`), `coverage_complete`, `judge_timeout_failures`, `unresolved_runs`, `prior_timeout_history_runs`, `complete_baseline_success_rate`, `complete_candidate_success_rate`, `complete_delta_success_rate`, and `complete_delta_ci95` alongside existing judged-only fields.
- **Typed fail-closed error codes**: `EVAL_RUN_IDENTITY_CONFLICT`, `EVAL_AGGREGATE_NO_JUDGED_RUNS`, `EVAL_AGGREGATE_COVERAGE_UNVERIFIABLE`, `EVAL_AGGREGATE_STALE_EVIDENCE`, `EVAL_AGGREGATE_STALE_PLAN`, `EVAL_AGGREGATE_HASH_MISMATCH`, `EVAL_JUDGE_TIMEOUT_PRESENT`, `EVAL_UNRESOLVED_RUNS_PRESENT`, `EVAL_COVERAGE_INCOMPLETE`, and `EVAL_GATE_REQUIRED_FAILED`.

## Horizon-1 CLI, RPC, HTTP, and Contract Interfaces (#2445, #2458, #2464)

- **Remote todo parity & read-only remote `observe.*` bridge (`#2445`)**:
  - `storage::Task` and `TaskRecordView` (`src/decapod/core/storage.rs`, `src/decapod/core/observability_projections/snapshot.rs`) expose `ref`, `component`, `depends_on`, `blocks`, and `intent_anchor` (with `ref` and `component` projected on `TaskRecordView`).
  - `DactylTodoStore::read_bridge()` and `DactylTodoStore::list_tasks_readonly_bounded(limit)` (`src/decapod/core/dactyl_todo.rs`) provide bounded read-only task listing; schema drift emits `REMOTE_TODO_SCHEMA_INCOMPATIBLE`.
  - `read_tasks_readonly_for_backend` and `read_tasks_readonly_with_remote_adapter` return `ReadonlyTaskReadOutcome` carrying `tasks`, `source` (`local_sqlite | remote_dactyl | unavailable`), `implicit_fallback_occurred: false`, and typed `RemoteReadDiagnostic` (`BackendUnavailable | ScopeMismatch`, e.g., `CLOUD_DATASTORE_READBACK_UNAVAILABLE`, `REMOTE_OBSERVE_SCOPE_MISMATCH`).
  - `cloud_parity_matrix::build_parity_matrix()` records `INV-TODO-METADATA-PARITY` and `observe.remote.read_bridge`, aligned 1-to-1 with `docs/datastore-v2/logical_contract_v1.json`.
- **Zero-config discovery CLI, RPC, and loopback HTTP (`#2458`)**:
  - CLI: `decapod discover [--format text|json] [--rev <REV>] [--max-files N] [--max-bytes N] [PATH]` (`src/decapod/cli.rs`, `src/decapod/core/discover.rs`, `docs/agent/command-contracts.md`), admitted before startup migrations, sessions, and worktree creation.
  - Allowlisted read-only RPC: `observe.discover` (`src/decapod/core/observability_projections/server.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`) returning `DiscoverProjection` (`schema_version = "decapod.observe.v1"`, `projection_schema_version = "decapod.discover.v1"`, `read_only = true`, `authoritative = false`).
  - Loopback HTTP: `GET /observe/v1/discover` accepting optional `rev`, `max_files`, `max_bytes`, `expected_repo_id`, and `schema_version` query parameters.
- **Intent intake CLI, RPC, and timeline projection (`#2464`)**:
  - CLI: `decapod todo --external-intent-uri <URI> [--sync-policy intake_only|mirror_verified_status] add ...` (`src/decapod/core/todo.rs`), attaching the validated canonical URI to the task's `ref` field and returning `external_intent_uri` and `intent_intake` (`decapod.intent.intake.v1`) in JSON output; `todo show` and `todo list` surface `external_intent_uri` whenever `ref` holds a recognized external intent URI.
  - Mutating RPC: `intent.intake` (`IntentIntakeParams`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`) and additive optional `external_intent_uri` / `sync_policy` parameters on `todo.add`.
  - Read-only timeline projection: `observe.timeline` (`src/decapod/core/observability_projections/timeline.rs`) projects `TimelineEntry.external_intent_uri` and `ActivityTimelineProjection.task_external_intent_uris` without mutating task or event state.
  - Outward proof projection helper: `intent_intake::build_verified_status_projection` produces `VerifiedStatusProjection` (`decapod.intent.proof-projection.v1`) strictly read-only.

## Causal SDLC Evidence Graph (`decapod.causal-graph.v1`) and Inquisition Engine (`decapod.inquisition.v1`) (#2446, #2447)

- **CLI surfaces (`src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  - `decapod inquisition {impact, coverage, root-cause, delivery-chain, handoff} [--format json|text]` and equivalent `decapod observe inquisition ...` execute strictly read-only before startup migrations, session acquisition, or trace appends.
  - `decapod observe graph [--commit <SHA>] [--stratum <STRATUM>] [--entity-kind <KIND>] [--format json|text]` projects `decapod.causal-graph.v1` strictly read-only.
  - `decapod observe ingest (--file <PATH> | --stdin) [--format json|text]` ingests bounded (`<= 256 KiB`), secret-redacted, non-authoritative external SDLC observations locally with zero network egress, composite `(extension_id, subject_key)` idempotency, TTL bounds (`1..=31536000` seconds), and automatic `storage_components` externalization for payloads exceeding 4 KiB.
- **RPC, HTTP observe, Capabilities & MCP surfaces (`src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/observability_projections/server.rs`, `src/decapod/core/observability_projections/qualification.rs`, `src/decapod/core/agent_interop/mcp.rs`)**:
  - Registers and advertises read-only `observe.causal_graph`, `inquisition.impact`, `inquisition.coverage`, `inquisition.root_cause`, `inquisition.delivery_chain`, and `inquisition.handoff` across `RPC_OPS`, `ALLOWLISTED_OBSERVE_RPC_OPS`, `generate_capabilities()`, `build_observation_capability_matrix()`, and 5 read-only MCP stdio tools (`decapod_inquisition_impact`, `decapod_inquisition_coverage`, `decapod_inquisition_root_cause`, `decapod_inquisition_delivery_chain`, `decapod_inquisition_handoff`), plus session-gated `observe.ingest` RPC.
  - Extends `ContextResolveParams` / `ContextResolveResult` and `DeterministicContextCapsule` (`query_embedded_capsule_with_inquisitions`) with optional bounded `inquisition_queries` / `inquisition_results` (omitted when absent to preserve legacy capsule canonical hashes).
- **Receipts & schemas (`src/decapod/core/causal_graph.rs`, `src/decapod/core/inquisition/*`, `src/decapod/core/context_bundle.rs`)**:
  - Every inquisition returns an `InquisitionEnvelope` (`decapod.inquisition.v1`) pairing an `InquisitionReceipt` (`query_digest`, `snapshot_id`, `snapshot_revision`, `revision_anchor`, `BoundedCoverage`, `SnapshotBudgetTelemetry`, `result_digest`, `blind_spots`, `abstentions`, `grants_current_readiness: false`) with its typed payload.
  - `inquisition.handoff` produces `PortableContextBundleV2` (`decapod.portable-context-bundle.v2`, `transcript_included: false`, `grants_current_readiness: false`) with canonical `bundle_hash`.

## Secret Reference, Extension Verification, PQC CBOM, and Merkle Compliance CLI/RPC Contracts (#2449, #2450, #2454)

The Rust helper `extension_sdk::marketplace::verify` takes a host request, manifest, actual artifact bytes and detached proof. It returns `MARKET_ROOTS_UNPROVISIONED` while platform trust roots are absent. Existing `ext verify` and `ext.verify` report SDK conformance only. Neither installs nor invokes a plugin. Manifest-only CLI and RPC inspections emit `artifact.sha256_format`. Only the CLI with `--artifact` also emits `artifact.sha256_integrity`. Supplying an empty artifact fails even if the digest matches. Check identifiers and outcomes contribute to the report digest. Recheck older reports with the file present before relying on a byte match.

- **CLI surfaces (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/docs_cli.rs`, `docs/agent/command-contracts.md`)**:
  - `decapod secret ref list --registry <PATH> [--format json|text]` / `inspect --registry <PATH> --id <ID>` / `drift --registry <PATH> [--observations <PATH>] [--referenced <ID>...]`: Strictly read-only, sessionless metadata operations enforcing `INV-ZERO-PLAINTEXT-SECRETS` and returning `decapod.secret.ref.v1` or `decapod.secret.drift.v1` JSON.
  - `decapod ext {init, lint, verify, simulate, package, admit, providers}` (`#2450`, `#2764`, `#2765`, `#2782`): Scaffolds open/closed starter plugins (`init`), runs author-lint (`lint`, `stage=author_lint`), runs adversarial conformance (`verify --manifest [--artifact]`, `stage=conformance`), runs the offline scrubbed-env sandbox simulator (`simulate --manifest --executable --fixture`, validating strict `decapod.plugin.rpc.v1` and `observe_delta` continuation contracts), packages immutable `decapod.plugin-release.v1` bundles (`package`), evaluates fail-closed runtime admission (`admit`, `decapod.marketplace-admission.v1`), and lists open reference providers (`providers`).
  - `decapod marketplace {search, inspect, login, library, restore, install, update, pin, status, rollback, remove, logout}` (`#2768`): Public Marketplace client and verified outside-repo binary installer with matching `marketplace.*` RPC operations.
  - `decapod machines {status, list, retire}` (`#2775`): Per-repository `<project>.decapod` machine registration (`refs/decapod/machines/*`), cached Ed25519 offline lease inspection, and monotonic slot retirement with matching `machines.*` RPC operations.
  - `decapod capabilities [--include-optional] [dismiss|undismiss <ID>]` (`#2769`): Opt-in, user/project-dismissible bounded optional capability hints in `CapabilitiesReport.optional_capabilities` and `DiscoverReport.optional_capability_hints`.
  - `decapod ext verify` RPC (`ext.verify`) now also accepts optional `artifact_path` and `artifact_hex`, paired with `ext.lint` and `ext.admit` in `interop::OP_META`, `rpc::static_capabilities()`, and `lib.rs` dispatch.
  - Published JSON Schemas (`assets/schemas/`): `plugin-rpc-v1.schema.json`, `extension-manifest-v1.schema.json`, `plugin-release-v1.schema.json`, `plugin-capabilities-v1.schema.json`, `marketplace-admission-v1.schema.json`, `continuation-observation-v1.schema.json`, `continuation-proposal-v1.schema.json`, and `examples/continuation-observe-delta-v1.example.json`.
  - `decapod crypto cbom [--path <DIR>] [--max-files <N>] [--format json|text]`: Deterministic zero-write repository CBOM scan emitting `decapod.cbom.v1`.
  - `decapod compliance check --framework <ID> [--evidence <PATH>] [--repo-id <ID>] [--commit-sha <SHA>]` / `compile-pack --framework <ID> [--hash-alg sha256|sha3_256] [--output <PATH>]` / `verify-pack --pack <PATH>`: Evaluates declarative framework controls (`soc2.v1`, `iso27001.v1`, `hipaa.v1`, `dora.v1`, `eu_ai_act.v1`), compiles Merkle-rooted `decapod.compliance_pack.v1` bundles, and verifies them completely offline (exiting nonzero on tampering or verdict fabrication).
- **RPC & capability discovery (`src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**:
  - Registers 7 strictly read-only, sessionless operations (`secret.ref.list`, `secret.ref.inspect`, `secret.ref.drift`, `ext.verify`, `crypto.cbom`, `compliance.check`, `compliance.verify_pack`) in `interop::OP_META` / `RPC_OPS`, `rpc::static_capabilities()`, `rpc::is_read_only_rpc_op()`, `lib.rs` session/worktree/cloud allowlists, and `docs/agent/command-contracts.md`, preserving zero `interop.drift.check` drift.
- **Additive envelope contracts (`src/decapod/core/action_admission.rs`, `src/decapod/core/confinement_assurance.rs`, `src/decapod/core/org_overlay.rs`, `src/decapod/core/proof_carrier.rs`, `src/decapod/core/cloud_dpop.rs`)**:
  - Extends `ActionClass` with `DeliveryRollback`, `FeatureFlagKillSwitch`, `SecretRotationTrigger`, and `ReleaseTrainPromote`; extends `ActionAdmissionRequest` with optional `secret_ref_ids: Vec<String>` and `ActionEffectReceipt` with optional metadata-only `lease_receipts` and `crypto_agility`; extends `ConfinementDenialCode` with `SecretCanaryLeakedInOutput` and `SecretCanaryLeakedInWorkspace`; and adds optional `crypto_agility: Option<CryptoAgilityDescriptor>` onto `OrganizationOverlayBundle` and `CarrierProofEnvelope` plus `PublicEd25519Jwk::crypto_agility_descriptor()`.
- **Verification suite (`tests/horizon1_wave3_secrets_ext_pqc.rs`)**: Exercises plaintext rejection (DSNs, PEMs, JWTs, static tokens, raw `value` keys), unconfined lease denial, OCI tmpfs `0400` lease + hex/UTF-8 canary redaction + emergency/RAII revocation, all 7 secret drift classes, `decapod.infra.graph.v1` fixtures & partial-coverage drift, `decapod.delivery.action.v1` enforcement, `grants_readiness: true` and SSRF/IMDS/redirect refusal, NIST FIPS 202 SHA3-256 KAT vectors, hybrid Ed25519+ML-DSA-65 / SLH-DSA / ML-KEM-768 custody round-trips, zero-write CBOM scans, offline Merkle compliance tamper/fabrication detection across all 5 frameworks, and real compiled CLI end-to-end execution.

## Wave 4 CLI, RPC, Configuration, and Verification Interfaces (#2448, #2451, #2455, #2457)

- **CLI Command Groups (`src/decapod/cli.rs::Command`, `src/decapod/lib.rs`)**:
  - `decapod group init|discover|status|convergence|blast-radius|lineage|verify-receipt` (`src/decapod/core/federation_group.rs::GroupCli`).
  - `decapod supply-chain sbom|verify|attest|bind-runtime|policy-check` (`src/decapod/core/supply_chain.rs::SupplyChainCli`).
  - `decapod fleet capsule-drift|handoff-compile|handoff-verify|postmortem` (`src/decapod/core/fleet_workforce.rs::FleetCli`).
  - `decapod delivery policy-eval|dispatch|readback|verify-receipts` (`src/decapod/core/delivery_execution.rs::DeliveryCli`).
  - `decapod data federation add|sources-add` (`src/decapod/plugins/federation.rs`) now accepts canonical `xrepo:<canonical_repo_id>:<kind>:<id>[@<sha256>]` provenance references alongside `file:`, `url:`, `cmd:`, `commit:`, and `event:`.
- **RPC & Capability Catalog (`src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**:
  - Registers 14 read-only, session-free RPC operations in `interop::rpc_catalog!`, `rpc::static_capabilities()`, `rpc::is_read_only_rpc_op()`, and `lib.rs::dispatch_wave4_kernel_rpc`: `observe.group.convergence`, `observe.group.blast_radius`, `observe.group.lineage`, `group.verify_receipt`, `observe.supply_chain`, `supply_chain.verify`, `supply_chain.bind_runtime`, `fleet.capsule_drift`, `fleet.handoff.verify`, `fleet.postmortem.propose`, `delivery.policy.evaluate`, `delivery.executor.dispatch`, `delivery.readback.reconcile`, and `delivery.receipt.verify`.
- **Configuration & Generated Agent Docs (`src/decapod/cli.rs`, `src/decapod/core/docs_cli.rs`, `docs/agent/{command-contracts,config-schema}.md`)**:
  - Adds opt-in `[supply_chain]` (`SupplyChainPolicyConfig`, skipped in serialized TOML when default) and `[delivery]` (`DeliveryPolicyV1`, skipped when default) sections to `DecapodProjectConfig` and regenerates `docs/agent/command-contracts.md` and `docs/agent/config-schema.md` via `decapod docs build`.
- **Verification Coverage (`tests/horizon_wave4_federation_supplychain_fleet_delivery.rs` + module unit tests)**: Exercises positive flows, CLI/RPC real-binary dispatch, zero-write member-repo verification, and all required negative controls across `#2448`, `#2451`, `#2455`, and `#2457`.

## Verification Envelopes, Data Governance, Metering, Principal Identity/Authz, and Maturity Scorecard CLI & RPC Contracts (#2452, #2453, #2456, #2459)

- **Zero-write CLI surfaces (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/docs_cli.rs`, `docs/agent/command-contracts.md`)**:
  - `decapod verify-envelope {evaluate, ai-lineage} --input <FILE> [--format json|text]`: Evaluates `decapod.verification-envelope.v1` and `decapod.ai-lineage.v1` payloads read-only (`grants_readiness: false`).
  - `decapod data-gov {schema-diff, classify, egress-audit}`: Runs static schema compatibility classification (`data_lineage.schema_graph.v1`), field-name metadata classification, and sink/egress allowlist auditing (`data_lineage.privacy_map.v1`, `row_sampling_performed: false`).
  - `decapod meter {record, ingest-focus, report, regression-check}`: Normalizes exact-integer commit-correlated counters (`decapod.resource-metering.v1`), ingests neutral FOCUS 1.0 usage feeds, and evaluates commit/IaC-correlated regressions.
  - `decapod identity {principal, authz, federation}`: Validates `decapod.principal.v1` descriptors, evaluates fail-closed `decapod.authz.policy.v1` requests (`allow | deny | abstain_requires_authority`), and checks zero-secret `decapod.federation.claims.v1` descriptors.
  - `decapod scorecard {evaluate|eval, explain, rubric} [--dir <PATH>] [--rubric <FILE>] [--evidence <FILE>] [--min-tier <TIER>] [--format json|text]`: Evaluates and explains declarative maturity rubrics (`decapod.scorecard.v1`, `decapod.scorecard-rubric.v1`) with exact integer ratios and `grants_readiness: false`.
- **Read-only sessionless RPC surfaces (`src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**:
  - Registers `verify.envelope.evaluate`, `data_gov.evaluate`, `observe.resource_accounting`, `identity.authz.evaluate`, and `observe.scorecard` (`read_only: true`, `session_required: false`) in `interop::OP_META`/`RPC_OPS`, `rpc::generate_capabilities()`, `rpc::is_read_only_rpc_op()`, early zero-write RPC dispatch in `lib.rs::run()`, and `dispatch_rpc_request_internal`, keeping `advertised_rpc_sessions_match_the_actual_entry_guards` and `doc_alignment` drift-free.
- **Verification suite (`tests/horizon_wave5_verification_data_identity_scorecard.rs`)**: Covers positive and negative controls across all four contracts plus black-box CLI and RPC zero-write filesystem byte-identity assertions.

## Wave 6 CLI, RPC, and Interoperability Surfaces (#2460–#2463)

All four Wave 6 CLI and RPC entrypoints dispatch through read-only zero-write paths before startup migrations, session writes, or `traces.jsonl` appends (verified by `tests/wave6_pinnacle_roadmap.rs` and `advertised_rpc_sessions_match_the_actual_entry_guards`), and are registered in `core::interop::OP_META`, `core::rpc::get_capabilities`, and `docs/agent/command-contracts.md` (`decapod docs build`):

- **Counterfactual simulation (`#2460`)**:
  - CLI: `decapod observe simulate [--dir <PATH>] [--base <REF> --head <REF>] [--patch <FILE>] [--request <JSON>] [--format json|text]` and `decapod observe simulate-verify --report <FILE> [--format json|text]`.
  - RPC: `inquisition.simulate` (`read_only: true`, `session_required: false`, params `InquisitionSimulateParams`) returning `decapod.simulation-report.v1`.
- **Policy-bounded autonomous maintenance (`#2461`)**:
  - CLI: `decapod govern maintenance verify-contract --program <FILE> [--format json|text]` and `decapod govern maintenance evaluate --program <FILE> --state <FILE> --candidate <FILE> [--format json|text]`.
  - RPC: `maintenance.evaluate` (`read_only: true`, `session_required: false`, params `MaintenanceEvaluateParams`) returning `decapod.maintenance-evaluation.v1`.
- **Formal verification proof lane (`#2462`)**:
  - CLI: `decapod govern formal verify --artifact <FILE> [--dir <PATH> | --context <FILE>] [--repo-id <ID>] [--commit <SHA>] [--hash-alg sha1|sha256] [--format json|text]`.
  - RPC: `verify.lane.formal` (`read_only: true`, `session_required: false`, params `VerifyLaneFormalParams`) returning `decapod.formal-proof-evaluation.v1`.
- **Federated post-quantum attestation & archival sealing (`#2463`)**:
  - CLI: `decapod attest publish --input <JSON> [--seal] [--retention-years 30] [--key-id <ID>] [--out <FILE>]`, `decapod attest verify-upstream --artifact <FILE> [--policy <JSON>] [--expected-repo-id <ID>] [--expected-commit <SHA>]`, and `decapod attest renew --seal <FILE> --reason <REASON> --pq-alg <ALG> --pq-key-id <ID> --pq-public-key-sha256 <SHA256> [--out <FILE>]`.
  - RPC: `attest.verify_upstream` (`read_only: true`, `session_required: false`, params `AttestVerifyUpstreamParams`) returning `decapod.archival-verify-verdict.v1`.

## Full-Payload Session-Bound DPoP Signer, Verifier, and Error Contracts (#2041)
- **DPoP signing & deterministic verification Rust APIs (`src/decapod/core/cloud_dpop.rs`)**:
  - Exports `DPOP_REQUEST_INTEGRITY_VERSION` (`1`), `MAX_DPOP_REPLAY_CACHE_ENTRIES` (`4096`), `MAX_DPOP_SCOPE_LEN` (`256`), `FIRST_PARTY_CLOUD_ORIGIN` (`"https://api.decapodlabs.ai"`), `DpopRequestIntegrity::{version_1, from_request, from_dactyl, with_scope, validate}`, `DpopSigningRequest`, `DpopFullRequest`, `DpopRequestExpectation`, `DpopReplayGuard::{new, with_capacity, check_and_record}`, `dpop_target_sha256`, `dpop_body_sha256`, `validate_base64url_sha256`, `validate_dpop_scope`, `canonical_origin`, `is_first_party_cloud_origin`, `url_matches_bound_origin`, `DeviceKeyMaterial::{sign_dpop_request_proof, sign_dpop_proof_with_integrity}`, and `verify_dpop_request_proof` (returning `VerifiedDpopClaims` including `decapod_req: Option<DpopRequestIntegrity>`).
  - Exports least-authority signer builders on `DeviceDpopSigner` and `ContainerBrokerDpopSigner` (`with_bound_origin`, `with_repository_scope`, `with_expected_access_token`, `with_expected_ath`, `with_strict_request_integrity`, `with_strict_session_binding`) plus `scoped_device_dpop_signer`, `requires_strict_request_proof`, and fail-closed `resolve_request_proof_signer_for_bearer`.
- **Container signer IPC extension (`src/decapod/core/container_signer.rs`)**:
  - Extends `ContainerSignRequest` with backward-compatible `#[serde(default, skip_serializing_if = "Option::is_none")] pub request_integrity: Option<DpopRequestIntegrity>` and structured denial codes `CONTAINER_SIGNER_AUDIENCE_MISMATCH`, `CONTAINER_SIGNER_INVALID_ATH`, `CONTAINER_SIGNER_SESSION_MISMATCH`, `CONTAINER_SIGNER_SESSION_REQUIRED`, `CONTAINER_SIGNER_INVALID_INTEGRITY`, and `CONTAINER_SIGNER_INTEGRITY_REQUIRED`.
- **Typed cloud auth error codes (`src/decapod/core/error.rs::CloudAuthErrorCode`, `src/decapod/core/cloud_client.rs::diagnostic_for_status_code`)**:
  - Adds `DeviceProofRequired`, `DpopBodyMismatch`, `DpopTargetMismatch`, `DpopRequestIntegrityMismatch`, `DpopRequestIntegrityRequired`, `InvalidRequestIntegrity`, `DpopOriginMismatch`, `DpopScopeMismatch`, and `DpopSessionBindingRequired` mapped to actionable `CloudAuthDiagnostic` guidance.
- **Verification suites (`tests/unit/core/cloud_dpop_tests.rs`, `tests/unit/core/container_signer_tests.rs`, `tests/cloud_dpop_full_payload_2041.rs`, `tests/cloud_dpop_e2e_1878.rs`)**:
  - Covers unit roundtrips, empty vs JSON body digests, query/path/method/body/ath/jkt/scope/skew/replay/version negative controls, Unix-socket container signer enforcement, and real loopback wire verification across Dactyl `CloudConnector` (`control_request_with_attempt`, `revoke_session`, `DeviceRefresh`, `401 use_dpop_nonce` retry, `RequestProof::bearer()` anti-downgrade, `DactylBridge`, `DactylProofControlTransport`, and local SQLite preservation).

## Hosted-Runner Capacity Retry & Evidence Contracts (#2069)
- **Blocker & guidance surface (`src/decapod/core/validation_runtime/snapshot.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/plugins/verify.rs`)**:
  - Typed blocker code `HOSTED_RUNNER_CAPACITY_EXHAUSTED` (registered in `SAFE_BLOCKER_LABELS`) emitted strictly when bounded retries for unacquired hosted-runner capacity cancellations are exhausted; genuine job failures, acquired cancellations, and mixed failures continue to emit `SNAPSHOT_NOT_READY` without masking failing job names.
  - `ValidationGuidance::for_hosted_runner_capacity_exhausted()` emits `next_action = "retry_after_hosted_runner_capacity_recovery"`, directing inspection of `github-runner-capacity-retries.json` and re-running `decapod validate` without weakening required platform checks.
- **Evidence schema (`decapod.github-runner-capacity-retries.v1`)**:
  - Written to `github-runner-capacity-retries.json` in the validation evidence directory whenever one or more unacquired hosted-runner capacity cancellations occur (copied into the final `decapod-readiness-*` directory alongside `github-stage-timing.json`).
  - Records `policy` (`max_retries`, `initial_backoff_ms`, `max_backoff_ms`), `source_head`, `accepted_base`, `retries_triggered`, `exhausted`, and per-attempt `attempts[]` entries (`workflow`, `run_id`, `failed_attempt`, `run_conclusion`, `classification`, `action`, `retry_number`, `backoff_ms`, `expected_next_attempt`, `recovered_attempt`, `url`, and `unacquired_jobs[]` with `job_id`, `job_name`, `labels`, `runner_id`, `runner_name`, `steps_count`, `created_at`, `started_at`, `completed_at`, `queued_duration_secs`).
  - `github-stage-timing.json` (`decapod.github-stage-timing.v1`) adds integer field `hosted_runner_capacity_retries`.
- **External-action capability & rerun HTTP contract (`src/decapod/core/external_action.rs`, `src/decapod/core/snapshot_provider/mod.rs`)**:
  - Adds `ExternalCapability::PreflightRetry` (`"preflight_retry"`), rejected by generic `authorize`/`execute` and admitted solely through `authorize_github_workflow_rerun` with an installed absolute `gh` executable and `AuthorizedGithubWorkflowRerun` seal (respecting explicit `.decapod/EXTERNAL_ACTIONS.json` allowlists/denies).
  - `OfficialCli::execute_github_rerun` classifies GitHub API rerun responses without leaking response bodies: `200..=202` succeeds, `401`/`403` (or `gh` exit `4`) fails with `PermissionDenied`, `408`/`500`/`502..=504` fails closed with `ConnectionAborted` preserving the HTTP status, and other non-`200..=202` responses fail closed with `InvalidData` preserving the HTTP status.

## Readiness Profile Next-Hop Workflow Contract (`#2487`, Step 1)
- **`readiness_profile::MUSL_TIMEOUT_WORKFLOW_DIGEST` & `reviewed_next_hop_workflow_digests()` (`src/decapod/core/readiness_profile.rs`)**:
  - Admits `(".github/workflows/ci.yml", "sha256:35d8a88dd14c6afeb76c58421a43e4be7fb1c96b16cba2cf25b51399fdaa86d6")` through `is_reviewed_workflow_digest` and maps it to `source::ConsumerProof::Separate` inside `SourceInventory::consumer_proof()`.
  - No public CLI flags, RPC schemas, or `.decapod/config.toml` keys change in Step 1; `tests/fixtures/ci_musl_timeout_2487.patch` defines the exact reviewed Step-2 `.github/workflows/ci.yml` diff (`musl-publication` `timeout-minutes: 20` -> `40`), and `tests/source_ci_profile_policy.rs::workflow_consumer_proof()` recognizes the admitted digest alongside `ATTEMPT_SCOPED_WORKFLOW_DIGEST_V2`.

## Knowledge Attribution, Pre-Truncation Conflict, and Bounded Capsule Contracts (#2493)
- **Additive Rust & JSON contracts (`src/decapod/plugins/knowledge.rs`)**:
  - Exports `ExplicitItemFeedbackSummary` and `log_retrieval_feedback_with_item_ratings(store, query, returned_ids, used_ids, outcome, source, item_ratings)` alongside existing `log_retrieval_feedback`.
  - Extends `KnowledgeContext` and `LessonRetrievalResult` additively with optional `unattributed_feedback`, extends `KnowledgeFeedbackSummary` and `LessonFeedbackCounts` with optional `explicit_item_ratings`, and extends `LessonRetrievalMetrics` with `coverage_incomplete`, `omissions_truncated`, `conflicts_truncated`, `emitted_omitted_count`, and `emitted_conflict_count` (`#[serde(default)]`).
  - `resolve_context`, `resolve_applicable_lessons`, and `decapod rpc --op context.resolve` share `apply_retrieval_feedback_event`, canonicalize applicability scopes on write and read, enforce `'/'` path-boundary matching, surface pre-truncation conflicts under small `max_results` and tight `max_capsule_bytes`, keep serialized response size `<= max_capsule_bytes`, and preserve advisory non-veto over `ApprovedPolicy`.
- **Verification suites (`tests/unit/plugins/knowledge_tests.rs`, `tests/knowledge_promotion_cli.rs`)**: Covers empty/ambiguous/wildcard/duplicate/out-of-result `used_ids`, explicit `item_ratings`, legacy raw-SQL event replay, positive 2-hurt control, exact/whitespace/case/legacy repeated-scope invariance, suffix-only filename boundary control, ultra-tiny byte-budget bounding, opt-out, supersession, `ApprovedPolicy` non-veto, insertion-order invariance, and real-binary `context.resolve` RPC parity.

## Protected Required-Case Evaluation & Observation-Bound Verdict Interfaces (#2495)
- **Additive CLI flags (`src/decapod/plugins/eval.rs::EvalCommand`)**:
  - `decapod qa eval plan`: adds optional repeatable `--required-case <JSON | key=value CSV>`, `--required-cases-file <PATH>`, and `--policy-version <VER>`. Plans omitting these flags preserve plain aggregate sampling (`schema_version = "1.0.0"`) unchanged.
  - `decapod qa eval ingest-run`: adds optional `--slot-index <N>`, `--supersedes-run-id <RUN_ID>`, `--deterministic-criterion-passed <true|false>`, `--fixture-version <VER>`, `--criterion-version <VER>`, and `--input-digest <DIGEST>`; emits `observation_digest`, `trace_hash`, `idempotent_replay`, `observation_changed`, and `verdict_invalidated`.
  - `decapod qa eval aggregate`: adds optional `--comparability-decision <TEXT>` and `--embed-portable-snapshot`; emits `evidence_manifest_digest`, `required_cases_passed`, `required_case_results`, and `has_portable_snapshot`.
- **Additive artifact schemas (`src/decapod/plugins/eval.rs`)**:
  - Exports `RequiredEvalCase`, `EvalObservationHistoryEntry`, `EvalRunEvidenceRecord`, `RequiredCaseVariantEvidence`, `RequiredCaseEvaluation`, and `PortableEvalSnapshot` on `EvalPlan`, `EvalRun`, `EvalVerdict`, `EvalVerdictHistoryEntry`, and `EvalAggregate` via backward-compatible `#[serde(default)]` fields.
  - Preserves existing `validate_eval_gate_if_required(&Path)` and `verify_eval_gate_for_publish(&Path)` function signatures while enforcing fail-closed live plan/manifest/observation verification.
- **Typed fail-closed error codes**: `EVAL_REQUIRED_CASE_INVALID`, `EVAL_REQUIRED_CASE_DUPLICATE`, `EVAL_REQUIRED_CASE_BUDGET_MISMATCH`, `EVAL_REQUIRED_CASE_REGRESSED`, `EVAL_REQUIRED_CASE_FAILED_BOTH`, `EVAL_REQUIRED_CASE_CRITERION_FAILED`, `EVAL_REQUIRED_CASE_UNRESOLVED`, `EVAL_REQUIRED_CASE_INCOMPARABLE`, `EVAL_RETRY_SELF_SUPERSESSION`, `EVAL_RETRY_IDENTITY_MISMATCH`, `EVAL_RETRY_SLOT_MISMATCH`, `EVAL_POLICY_VERSION_BUMP_REQUIRED`, `EVAL_COMPARABILITY_DECISION_REQUIRED`, and `EVAL_EVIDENCE_UNAVAILABLE`.
- **Verification suite (`tests/eval_kernel.rs`)**: Exercises the exact 4/5 swap table (plain sampling pass vs opt-in required-case fail with `delta=0.0`, CI `[-0.4, +0.6]`), clean control, reversed ingestion order invariance, failed-both, independent criterion override resistance, missing required case masked by unrelated repeats, slot-aware retries preserving superseded attempts, incomparable metadata, versioned oracle/policy comparability gating, observation mutation detaching prior verdicts and rejecting idempotent judge replay, repair/rerun restoration, post-aggregation case-swap detection, missing-plan fail-closed refusal, and verified vs tampered portable snapshots alongside all `#2415` timeout tests.

## Dependent Proof Invalidation, Adopted-Decision Reverse Trace, and Semantic Inventory Contracts (#2492, #2494, #2277)
- **Dependent proof invalidation & cold continuation APIs (`src/decapod/core/obligation_ledger.rs`, `src/decapod/core/trajectory.rs`, `src/decapod/plan_governance.rs`)**:
  - Exports `InvalidationReason::{MissingDependencyCoverage, ConflictingDependencyRevision, MaterialDependencyDrift, OpenBlockingDefect}`, `DependencyDriftDisposition`, `DependencyRevisionSupersession`, `CompleteDependencyRevisionBase`, `evaluate_dependent_proof_invalidation_with_options`, `TrajectoryArtifact::{conflicting_dependent_proof_ids, conflicting_defect_disposition_ids}`, `ContinuationProofApplicability::InvalidatedByDependencyBinding`, and `reconstruct_cold_continuation_snapshot_with_dependencies`.
- **Adopted decision, advisory retrieval, and offline reverse-trace APIs (`src/decapod/plugins/decide.rs`, `src/decapod/core/observability_projections/source_provenance.rs`, `src/decapod/core/observability_projections/supervisory.rs`, `src/decapod/core/recovery_plan.rs`, `src/decapod/core/evidence_query.rs`)**:
  - `decide`: exports `ADOPTED_DECISION_SCHEMA_VERSION` (`"decapod.adopted-decision.v1"`), `ADOPTED_DECISION_MARKER`, `UpstreamVisibilityPolicy`, `AdoptedDecisionStatus`, `AdvisorySourceRef`, `AdoptedDecisionAccount`, `AdoptedDecisionRecord`, `AdvisoryRetrievalRecord`, `UpstreamPerturbationKind`, `UpstreamVisibilityEvaluation`, `DecisionCheckBindingEvent`, `DecisionCheckObservationEvent`, `compute_adopted_decision_digest`, `record_adopted_decision`, `parse_adopted_decision`, `read_adopted_decisions_readonly`, `record_advisory_source_retrieval`, `evaluate_upstream_perturbation`, `record_decision_check_binding`, `record_decision_check_observation`, and `reconstruct_repository_decision_lineage`.
  - `source_provenance`: exports `DECISION_VERSION_TRACE_SCHEMA_VERSION` (`"decapod.observe-decision-version-trace.v1"`), `DecisionVersionTraceQuery` (no `task_id` parameter), `DecisionVersionTarget`, `DependentWorkKind`, `DependentWorkDisposition`, `ObservedDecisionCheckOutcome`, `DecisionDependentItem`, `DecisionVersionTraceCoverage`, `BoundedDiscrepancySummary`, `DecisionVersionTraceProjection`, and strictly read-only `project_decision_version_trace(repo_root, query)`.
  - `recovery_plan` & `supervisory` (`decapod observe supervisory --format json|text`): exports `BoundedDiscrepancyReturn`, `derive_bounded_discrepancy_recovery(report, binding)`, `supervisory::smallest_actionable_discrepancy(proj)`, and additive optional `SupervisoryReentryProjection::smallest_actionable_discrepancy` (`#[serde(default, skip_serializing_if = "Option::is_none")]`) serialized directly in `decapod observe supervisory --format json` and rendered in `render_supervisory_human`, returning rank-0 smallest actionable discrepancy + canonical `source_ref` with `grants_authority = false` and `authorizes_mutation = false`.
  - `evidence_query`: exports `TraversalSupportClass::{ReverseTraversable, DirectionalOnly, Unsupported}`, `descriptor_traversal_support`, and relation descriptors `external_source_advisory_retrieval`, `adopted_decision_supersession`, `adopted_decision_bound_check`, and `bound_check_dependent_obligation`.
- **Semantic inventory & conformance suites (`docs/datastore-v2/logical_contract_v1.json`, `tests/obligation_ledger_tests.rs`, `tests/unit/plan_governance_tests.rs`, `tests/supervisory_reentry_2053_2054.rs`, `tests/decision_version_trace_2494.rs`, `tests/datastore_contract.rs`, `tests/single_datastore.rs`, `tests/semantic_inventory_conformance_2277.rs`)**:
  - `docs/datastore-v2/logical_contract_v1.json` pins `release = "0.194.1"`, `pinned_source_sha = "20085bec8a6f9f59a52fe4d1cb2ee81ffc63b261"`, `inventory_digest = "sha256:c0ae970d8008114fa0e6c83c6f0eec118ec97070f8c667b749154b2d030653f4"`, 38 live-verified SQLite tables, 26 directionality/granularity/effective-time/pagination-annotated relationships, and 7 canonical paths including `source_led_reverse_provenance_2394` and `adopted_decision_reverse_trace_2494` while keeping all `read_side_observation_operations[*].cloud_support != "implemented_operational"`.

## Provider Handoff, Post-Denial Reconciliation, R0 Succession, and Revocation Coverage Contracts (#2145, #2483)
- **Action effect reconciliation (`src/decapod/core/action_admission.rs`)**:
  - `ReconciliationStatus` adds `denied_witnessed_non_effect`, `denied_unobserved_evidence`, and `denied_effect_occurred_breach` alongside existing variants; `ActionEffectReceipt` exposes optional `boundary_observability` (`decapod.boundary-observability.v1`) and `residual_trust_assumptions` (`decapod.residual-trust-assumptions.v1`) populated by `reconcile_action_effect` and `reconcile_action_effect_authoritative`.
  - Qualification tests: `tests/action_admission_2031.rs` (`issue_2145_three_way_post_denial_reconciliation_and_authoritative_readback`, `issue_2145_provider_handoff_second_consumer_with_independent_enforcement_evidence`) and `tests/cloud_security_evidence_2179.rs`.
- **Archival succession, 5-layer verification, conflicting issuers & freshness replay (`src/decapod/core/pq_archival_seal.rs`)**:
  - `OfflineTrustPolicy` adds optional `accepted_amendment_rules`, `key_scopes`, `required_scope`, `authorized_source_names`, `issuer_precedence`, and `observed_enforcement_status` (`#[serde(default)]`, preserving full backward compatibility with pre-`#2145` JSON policies).
  - `ArchivalRenewalLink` adds optional `succession_certificate` (`AuthoritySuccessionCertificate`), `claimed_scopes`, and `governance_records` (`ArchivalGovernanceRecord`), preserving byte-identical legacy digests when omitted.
  - `ArchivalVerificationVerdict` adds `layers` (`ArchivalVerificationLayers`), `admitted_keys`, `preserved_governance_records`, and `residual_trust_assumptions` (`ArchivalResidualTrustAssumptions`).
  - Library entrypoints: `issue_authority_succession_certificate`, `sign_archival_governance_record`, `append_archival_renewal_with_governance`, `sign_issuer_policy_statement`, `adjudicate_conflicting_issuers`, and `adjudicate_freshness_operation`.
  - Qualification tests: `tests/wave6_pinnacle_roadmap.rs` (`issue_2145_r0_only_succession_five_layers_negative_controls_and_conflicting_issuers`) and `tests/action_admission_2031.rs`.
- **Enterprise revocation coverage (`src/decapod/core/enterprise_auth.rs`, `decapod auth verify-revocation`)**:
  - `RevocationFeed` adds optional `require_subject_scoped_coverage` and `max_staleness_seconds` (`#[serde(default)]`); `AuthRevocationReport` adds `coverage_complete` and `observed_at_epoch`.
  - Distinct fail-closed error codes returned by `auth_verify_revocation` and `decapod auth verify-revocation`: `REVOCATION_SUBJECT_COVERAGE_MISSING`, `REVOCATION_DELEGATOR_COVERAGE_MISSING`, and `REVOCATION_COVERAGE_STALE_OR_REGRESSED` (preserving `AUTH_PRINCIPAL_REVOKED`, `AUTH_SESSION_EXPIRED`, and `AUTH_REVOCATION_UNAVAILABLE`).
  - Qualification tests: `tests/enterprise_auth_effective_config_2483.rs` (`revocation_coverage_distinguishes_missing_principal_missing_delegator_regressed_stale_and_valid` and `delegator_revocation_epoch_and_expiry_fail_closed_and_invalidate_custody`).

## Instance-Owned Upgrade Preservation & Declared External TOML Configuration (#2601, #2602)
- **`.decapod/config.toml` schema (`src/decapod/cli.rs`)**:
  - `[upgrade]` (`InstanceUpgradePolicyConfig`): `preserve_paths: Vec<String>` and `include_protected_paths: bool` (defaults to `false` so existing `governance.protected_paths` users retain exact behavior).
  - `[[external_configs]]` (`ExternalConfigDeclaration`): `namespace`, `path`, `presence` (`optional | required`), `precedence`, `protect_on_upgrade` (default `true`), optional `description`, and typed `fields` (`string | integer | boolean | string_list | table`, bounds, `allowed_values`, `sensitive`).
- **CLI & RPC surfaces (`src/decapod/cli.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**:
  - `decapod config external [--namespace <ns>] [--include-values] [--redact-sensitive] [--rev <rev>] [--json]` / RPC `config.external` (`decapod.external-config.v1`): resolves declared external TOML configs with redacted provenance by default (`authority = "application_only"`), rejecting traversal, symlink escapes, redirects/cycles, corrupt TOML, collisions, and forbidden governance keys (`EXTERNAL_CONFIG_AUTHORITY_DENIED`).
  - `decapod config preservation [--rev <rev>] [--json]` / RPC `config.preservation` (`decapod.upgrade.preservation.v1`): exposes effective instance-owned preservation paths resolved from accepted local policy.
  - `decapod config upgrade-plan --base <rev> --upstream <rev> [--branch <ref>]` / RPC `upgrade.plan` (`decapod.upgrade.plan.v1`): plans a preserved upgrade tree without modifying the working tree, failing closed on upstream policy removal (`UPGRADE_POLICY_DOWNGRADE`) or submodules (`UPGRADE_SUBMODULE_DENIED`).
  - `decapod config upgrade-verify --base <rev> --upstream <rev> --candidate <rev>` / RPC `upgrade.verify` (`decapod.upgrade.verify.v1`): verifies candidate lineage and exact preserved blob/subtree OIDs, modes, and absence.
  - `decapod config upgrade-apply --base <rev> --upstream <rev> --candidate <rev>` / RPC `upgrade.apply` (`decapod.upgrade.apply.v1`): re-checks `HEAD == base`, working-tree cleanliness, and verification invariants before fast-forwarding without resetting local work.
- **Qualification tests**: `tests/instance_config_upgrade_2601_2602.rs`.

## Unified Docs Manifest & Clean-Clone Continuity Verification Contracts (#2618, #2619)
- **Product documentation manifest (`docs/docs.json`, `docs/book/src/SUMMARY.md`, `docs/book/src/workflows/clean-clone-continuity.md`, `#2618`)**: Declarative JSON manifest enumerating all 32 book chapters including `workflows/clean-clone-continuity` without duplicating prose or linking to `.decapod/managed/specs`, cross-linking standalone Memoria (`https://decapodlabs.ai/docs/memoria/`, `DecapodLabs/memoria#130`) as an optional lead source.
- **Redacted continuity fixture & executable verification suite (`tests/fixtures/replacement_agent_continuity_2619.json`, `tests/replacement_agent_continuity_2619.rs`, `#2619`)**: Exercises clean clones at `SHA-1`/`SHA-2`, ungoverned repos, denied siblings, revoked access, no-Memoria mode, and conflicting sibling decisions with zero worktree mutation.

## Cross-Principal Peer Collaboration & Delegation Revocation Contracts (#2681)
- **Session-authenticated RPC operations (`src/decapod/core/interop.rs`, `src/decapod/lib.rs`, schema `decapod.peer-collaboration.v1`)**:
  - `todo.delegation.revoke`: persists `task.delegation.revoke` (`DelegationRevocationRecord`) scoped by `task_id`, optional `delegation_id`/`scope`, `epoch`, `revoked_by`, and `reason`.
  - `peer.request.propose`, `peer.request.withdraw`, `peer.request.list`: bounded peer handoff proposal, authorized withdrawal, and read-only discovery (`grants_authority: false`, `creates_custody: false`).
  - `peer.gap.propose`, `peer.gap.reconcile`: records independent gap proposals (`peer.gap.propose`) and emits deterministic `GapReconciliationReport` with multi-actor provenance and conflict preservation.
  - `peer.integration.evaluate`: evaluates `PeerContribution[]` (carrying optional `result_id`, `result_status`, `intent_ref`, `base_sha`, `candidate_head_sha`, `supersedes_head_sha`, and `authorized_replacement_ref`) against exact `ComposedCandidate` (`base_sha`, `composed_head_sha`, `composed_tree_sha`, `composed_checks`, `accepted_criteria` with optional `required_results`, `intent_amendments`, and `result_conflict_resolutions`) into an order-invariant `ComposedIntegrationVerdict` with optional `RequiredResultsDiagnostics` (`#2895`).
  - `peer.impossibility.record`, `peer.state.recover`: evaluates/persists impossibility claims (`peer.obligation.impossibility_claim` / `peer.obligation.blocked`) and reconstructs read-only `PeerCollaborationRecoverySnapshot` across cold session replacement.
- **CLI actor-identity contracts (`src/decapod/core/todo.rs`, `src/decapod/plugins/federation.rs`, `src/decapod/core/obligation.rs`)**:
  - `decapod todo claim|renew|yield --agent <id>` fails closed with `AGENT_IDENTITY_FORGED` when `<id>` disagrees with an authenticated non-unknown `DECAPOD_AGENT_ID`.
  - `decapod data federation add [--actor <id>]` rejects any explicit `--actor` conflicting with an authenticated non-unknown `DECAPOD_AGENT_ID` with `AGENT_IDENTITY_FORGED` while preserving the `"decapod"` system default when `--actor` is omitted.
  - `decapod todo comment` and `decapod obligation add` record the authenticated session actor in canonical event/metadata provenance.
- **Qualification suite**: `tests/peer_collaboration_2681.rs`.

## External Meta-Harness Qualification (`#2693`, `#2694`, `v0.199.0` / `v0.200.0`)

- **Sanitized conformance receipt:** `docs/conformance/observed-omnigent-host-qualification-v0.199.md` records empirical, zero-integration-code qualification of `omnigent 0.27.0` as an independent execution host over `decapod 0.199.0`/`0.200.0` across two heterogeneous native Omnigent harnesses (`codex-native-ui` and `opencode-native-ui` `v2.0.32`), external cold handoff (`native agy 1.6.3`), rootless Podman `oci_confined` isolation (`observed_oci_isolation`), local server-side `pre-receive` protected-branch enforcement, a 4-class qualification matrix, and governance recovery friction reconciliation (`#2574`, `#2686`, `#2390`, `#2682`, `#2675`, `#2676`), while preserving upstream Omnigent incompatibilities and the `blocked` hosted-GitHub `#2694` verdict honestly.

## Reflexive Verifier Integrity & Knowledge Promotion Contracts (`#2587`)
- **Repository transition & dual-root verifier contract (`src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_runtime.rs`):** `verify_accepted_transition_mode` preserves Layer B `DualRootRequired` for all `intact_accepted_commands` (never globally disabled by an unrelated command's missing legacy path or glob/directory arguments), includes modified accepted base test-suite files under generic test runners in `base_verifier_paths`, and requires independent transition authorization (`POLICY_TRANSITION_DECISION_REQUIRED`) with explicit `ACCEPTED_VERIFIER_ROLLBACK` / `ACCEPTED_VERIFIER_DELETED` diagnostics when a candidate reverts an accepted verifier to a previously superseded revision or deletes it.
- **Forward rollback epoch & recursive pass validation (`src/decapod/core/reflexive_assurance.rs`, `src/decapod/core/validate.rs`):** `AtomicPromotionState` exposes `record_forward_rollback_epoch`, `revoked_epochs()`, and `is_epoch_revoked(u64)`. `validate_recursive_improvement_passes_if_present` enforces `REFLEXIVE_FORBIDDEN_PATH_MODIFIED`, `REFLEXIVE_UNDECLARED_SURFACE_TOUCHED`, and `REFLEXIVE_SURFACE_REQUIRES_APPROVAL` against live `git diff` + `classify_reflexive_surfaces`.
- **Uniform knowledge promotion separation (`src/decapod/core/storage_contracts.rs`, `src/decapod/core/validate.rs`):** `validate_knowledge_promotion` and `validate_knowledge_promotions_if_present` enforce `PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED` (`approved_by != actor`, case-insensitive) uniformly across default SQLite, Memoria-backed, and `backend = "state"` sidecar promotion records.

## Governed Research Qualification & Architectural Independence Monograph Artifacts (#2856, #2857)
- **OpenResearch qualification contract (`docs/research/openresearch-harness/qualification.v1.json`, `qualification-report.md`):** Declares machine-readable schema `decapod.openresearch-harness-qualification.v1` covering `upstream_harness` inspection (`alexhraber/OpenResearch` @ `98dc88ba`, `direct_publish_paper_exposed_in_orx_proxy: false`), `research_corpus_separation` (`https://github.com/DecapodLabs/research`, `studies/DL-RES-002-authority-is-not-intelligence/`), five formal governing propositions (`ORX-1`..`ORX-5`), six lifecycle contracts (`grants_scientific_validity: false`), and an explicit `verified_today` / `partially_qualified` / `not_yet_demonstrated` qualification matrix marking `#2855` OpenComputer as `planned_not_executed`.
- **Authority Is Not Intelligence monograph & reproducibility contract (`docs/research/authority-independence/`):** Publishes `Authority_Is_Not_Intelligence.tex` (with 2 original TikZ vector figures), verified `references.bib` (39 primary references including 15 classical CS foundations), Tectonic-compiled `Authority_Is_Not_Intelligence.pdf` (23 pages, zero undefined citations/refs), `ABSTRACT.md`, `REPRODUCIBILITY_MANIFEST.json` (`decapod.research-reproducibility-manifest.v1`), `CITATION.cff`, `citation.bib`, and `AUTHOR_REVIEW_PACKAGE.md`. Supersedes and removes the earlier narrow `docs/research/omnigent-companion/` directory to avoid duplicate packages.
- **Offline verification entrypoint (`docs/research/verify_research_packages.py`):** Deterministically verifies JSON validity, PDF header and SHA-256 bindings against `REPRODUCIBILITY_MANIFEST.json`, committed Decapod conformance artifact hashes, absence of superseded `omnigent-companion/` duplicates and deprecated disclosure files, absence of `U+2014` em-dashes, canonical `DecapodLabs/research` corpus references, and public-safety redaction patterns without altering any Rust crate or test target.

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- CLI/RPC/protocol surfaces (27): `assets/tools/laya-native/src/lib.rs`, `assets/tools/laya-native/src/main.rs`, `bindings/typescript/README.md`, `bindings/typescript/native/Cargo.lock`, `bindings/typescript/native/Cargo.toml`, `bindings/typescript/native/build.rs`, `bindings/typescript/native/src/lib.rs`, `bindings/typescript/package.json`, `bindings/typescript/src/index.ts`, `bindings/typescript/src/node-env.d.ts`, `bindings/typescript/test/client.test.ts`, `packages/pi-decapod/README.md`, `packages/pi-decapod/package.json`, `packages/pi-decapod/src/index.ts`, `packages/pi-decapod/test/pi_extension.test.ts`, `src/decapod/cli.rs`, (+11 more)
- Manifest authority path: `.decapod/managed/.manifest.json`
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `bccf7876af79206f9d0d2e76e1c3e363b8906b8793e7044aa377be721ede0325`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (14 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (44 files), `bindings/` (9 files), `docs/` (4 files), `examples/` (1 files), `packages/` (4 files), `src/` (389 files), `tests/` (407 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->
