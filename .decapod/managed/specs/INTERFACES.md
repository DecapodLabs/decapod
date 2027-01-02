## Sidecar Witness Repair CLI (#2904) & Dual-Root Base-Parity Blocker Contract (#2915)

- **`decapod state repair-witnesses [--dir <DIR>] [--dry-run] [--format text|json]` (`#2904`, `src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/witness_store.rs`)**:
  - Exposes `StateCommand::RepairWitnesses` returning structured `WitnessRepairReport` (`status`: `"healthy" | "absent" | "corrupt_dry_run" | "repaired"`, exact `witness_db_path`, `size_bytes`, `sha256`, `planned_quarantine_path` / `quarantine_path`, and quarantined sidecar paths). Fails closed with `STATE_SIDECAR_NOT_INITIALIZED` when `<parent>/<repo>.decapod` is absent.
  - Preserves `DecapodError::StorageError` (`StorageFailureKind::Corrupt`) on `HostWitnessStore` open/init errors while appending an actionable remediation hint pointing to `decapod state repair-witnesses --dry-run` and `decapod state repair-witnesses`.
- **Dual-Root Pass 1 `BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE` blocker (`#2915`, `src/decapod/core/validation_runtime.rs`, `src/decapod/core/native_proof/snapshot.rs`)**:
  - Exposes `AcceptedBaseParity::{BasePassed, BrokenOnAcceptedBase, Inconclusive}`, `DualRootPass1Failure`, `classify_dual_root_pass1_failure`, `format_dual_root_pass1_failure`, `diagnose_accepted_base_parity`, and `snapshot::accepted_base_divergent_paths`.
  - Emits `BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE` (still fail-closed, `publication_ready = false`) only when the exact same overlaid verifier fails on unmodified `accepted_base_sha`; `BasePassed` and `Inconclusive` preserve `ACCEPTED_BASE_VERIFIER_FAILED`.

## Fast `specs.refresh` Dockerfile Pin (#2945), Remote-Only Disk Reserve (#2946) & CLI Guidance Contracts (#2947)

- **`decapod rpc --op specs.refresh` (`#2945`, `src/decapod/lib.rs`, `src/decapod/core/project_specs.rs`)**: Preserves the existing `SpecsRefreshResult` JSON wire schema while also refreshing an existing `.decapod/managed/Dockerfile.decapod` via `refresh_specs_and_existing_managed_dockerfile` (no-op if absent). `RELEASE_PROJECTION_DRIFT` error text now directs callers to `decapod rpc --op specs.refresh` (or `decapod govern project-check --refresh-specs`).
- **`WORKSPACE_DISK_SPACE_LOW` startup preflight (`#2946`, `src/decapod/core/proof.rs`, `src/decapod/core/workspace_capacity.rs`)**: `ProjectProofConfig::uses_remote_only_validation` identifies committed remote-only preflight repos; when `workspace.min_free_bytes` is omitted, `require_validate_disk_headroom` enforces `default_remote_validate_reserve` (`<= 4 GiB`, floor label `"default remote-preflight host reserve"`) while preserving committed `min_free_bytes` and the 32 GiB `default_host_reserve` for all local-proof repos.
- **`decapod govern plan review-spec` & `decapod govern artifacts verify-checkpoints` (`#2947`, `src/decapod/cli.rs`, `src/decapod/plan_governance.rs`, `src/decapod/core/workspace.rs`)**: `--help` and rejection errors enumerate `.decapod/managed/specs/{INTERFACES,ARCHITECTURE,SECURITY,OPERATIONS}.md`; `PUBLICATION_MATERIAL_BINDING_REQUIRED` retains its exact code/prefix while appending `--base-branch $(git rev-parse ...) --head-ref $(git rev-parse ...) --target-base ... --publication-material`.

## Remote Tag Drift & Blocker Output (#2582), Reconcile-Merge Consolidation CLI (#2830) & Slot Release Interfaces (#2948)

- **Remote tag drift diagnostics & text blocker formatter (`#2582`)**:
  - `src/decapod/core/snapshot_provider/snapshot.rs`: `describe_remote_tag_drift` emits `REMOTE_TAGS_UNFETCHED` with sampled unfetched `refs/tags/*` names and `git fetch origin --tags` guidance when only remote-only tags differ, and explicitly labels `local unpublished tag(s)` and `mismatched object IDs` otherwise.
  - `src/decapod/core/validation_runtime.rs`: exports `pub fn format_blockers_text(blockers: &[Blocker]) -> Vec<String>`, invoked by `run_validate_command_remote` in text mode while `--format json` continues emitting the complete per-obligation `readiness.blockers` array.
- **Audited workstream consolidation CLI & schema contracts (`#2830`)**:
  - CLI (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `docs/agent/command-contracts.md`): `decapod govern artifacts reconcile-merge [--allow-dropped-spec-headings] [--consolidate-workstreams --primary <CHANGE_ID> --absorbed <CHANGE_ID> --reason <REASON>]`. Clap enforces `--primary`, `--absorbed`, and `--reason` whenever `--consolidate-workstreams` is passed.
  - Public Rust API (`src/decapod/core/governance_document.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`): exports `WorkstreamConsolidation`, `GovernanceDocument.consolidations` (omitted from JSON when empty for backwards compatibility), `ConsolidateWorkstreamsRequest`, and `ReconcileMergeOptions.consolidate_workstreams`.
  - Fail-closed diagnostic codes: `GOVERNANCE_MERGE_AUTHORITY_CONFLICT` (default refusal with exact opt-in hint), `GOVERNANCE_CONSOLIDATION_REASON_REQUIRED`, `GOVERNANCE_CONSOLIDATION_IDENTITY_MISMATCH`, and `GOVERNANCE_CONSOLIDATION_UNPROVEN_WORKSTREAM`.
- **Host validation slot release helper (`#2948`)**:
  - `src/decapod/core/validate_slot.rs`: exports `pub fn release_before_remote_wait(guard: Option<ValidateSlotGuard>) -> bool`, enforced structurally prior to `run_current_workbranch_readiness_with` in `src/decapod/validation_scope.rs` and verified end-to-end in `tests/local_preflight_2848.rs`.

## Inline Poll-Loop Heartbeat (#2907), Merge Spec Heading Audit (#2909) & Normalization Interfaces (#2898)

- **Inline remote-CI poll-loop lease heartbeat (`#2907`)**:
  - `src/decapod/core/snapshot_provider/automatic.rs`: `PollLeaseHeartbeat<'a>` (`PollLeaseHeartbeat::DEFAULT_INTERVAL`, `PollLeaseHeartbeat::new`, `PollLeaseHeartbeat::maybe_renew`) and `wait_for_source_runs_with_retry_policy_and_heartbeat`.
  - `src/decapod/core/validation_runtime/snapshot.rs`: `SnapshotHost::with_poll_lease_heartbeat` and blocker code `"TASK_LIFECYCLE_CUSTODY_CHANGED"` surfaced in `SnapshotHost::select`.
  - `src/decapod/core/todo.rs` & `src/decapod/core/todo_state.rs`: crate-internal `ValidationLeaseHeartbeatReceipt`, `todo::heartbeat_validation_lease_for_actor`, `todo::heartbeat_validation_lease_for_actor_at`, and `todo_state::heartbeat_validation_lease_state_at`.
  - `src/decapod/core/validation_history.rs`: `ValidationBinding::task_custody(&self) -> (&str, &str, i64)`.
- **Living Specs heading regression audit & `reconcile-merge` CLI (`#2909`)**:
  - CLI (`src/decapod/cli.rs`, `src/decapod/lib.rs`): `decapod govern artifacts reconcile-merge [--allow-dropped-spec-headings]`. Without the flag, any dropped accepted-base `

## ` heading in `.decapod/managed/specs/*.md` fails closed with `SPEC_HEADING_REGRESSION`; with `--allow-dropped-spec-headings`, reconciliation succeeds while emitting a structured `WARNING: SPEC_HEADING_REGRESSION: ...` diagnostic to `stderr` and preserving JSON `GovernanceDocument` output on `stdout`.
  - Public Rust API (`src/decapod/core/project_specs.rs`): `SPEC_HEADING_REGRESSION_CODE`, `SpecHeadingRegression`, `SpecHeadingAuditReport` (`has_regressions`, `format_diagnostic`), `extract_top_level_spec_headings`, `audit_spec_heading_regressions_against_working_tree`, and `audit_spec_heading_regressions_between_commits`.
  - Public Rust API (`src/decapod/core/governance_document.rs` / `merge_reconcile.rs`): `ReconcileMergeOptions`, `ReconcileMergeOutcome`, `reconcile_merge`, and `reconcile_merge_with_options`.
- **Formal Factory normalization contracts (`#2898`)**:
  - `src/decapod/core/trajectory/execution.rs`: `normalize_governed_pattern` rejects `?`, `[`, and `]` identically to `normalize_governed_path`.
  - `src/decapod/core/validation_history.rs`: `evaluate_target_verification_status` normalizes leading `./` segments in `ReleaseTransitionClaim.changed_paths` and `ReleaseExemptionPolicy.allowed_exemption_paths` via `normalize_exemption_rel_path`.

## Container/VirtioFS-Aware Checkout Observation Timeout Contracts (#2908)

- **Environment variable & constants (`src/decapod/core/workspace.rs`)**:
  - `OBSERVE_CHECKOUT_TIMEOUT_ENV` (`DECAPOD_OBSERVE_CHECKOUT_TIMEOUT_SECS`): optional positive integer seconds clamped strictly to `[15, 180]` (`MIN_OBSERVE_CHECKOUT_TIMEOUT_SECS = 15`, `DEFAULT_OBSERVE_CHECKOUT_TIMEOUT_SECS = 15`, `CONTAINER_OR_LOAD_OBSERVE_CHECKOUT_TIMEOUT_SECS = 45`, `MAX_OBSERVE_CHECKOUT_TIMEOUT_SECS = 180`; `0`/invalid falls back to bounded default).
  - Public helpers & types: `OBSERVE_CHECKOUT_TIMEOUT_UNDER_LOAD_MARKER` (`"TIMEOUT_UNDER_LOAD"`), `resolve_observe_checkout_timeout_from_raw`, `resolve_observe_checkout_timeout`, and `CheckoutObservationTimeout::{to_decapod_error}`.
  - Backwards-compatible `observe_checkout(path: &Path) -> CheckoutIdentity` retains its exact signature and fails closed (`registered = false`) on timeout; crate-internal `observe_checkout_checked(path: &Path) -> Result<CheckoutIdentity, CheckoutObservationTimeout>` drives `src/decapod/core/authoring.rs`.
- **Fail-closed diagnostics & embedded docs (`src/decapod/core/workspace.rs`, `src/decapod/core/authoring.rs`, `docs/agent/error-recovery.md`)**:
  - Timed-out `git worktree list --porcelain -z` emits `AUTHORING_CHECKOUT_UNVERIFIED: TIMEOUT_UNDER_LOAD` citing `decapod workspace prune-merged` and `DECAPOD_OBSERVE_CHECKOUT_TIMEOUT_SECS` (up to `180s`), never `AUTHORING_CHECKOUT_CHANGED`.
  - Embedded `docs/agent/error-recovery.md` documents `AUTHORING_CHECKOUT_UNVERIFIED: TIMEOUT_UNDER_LOAD`, `decapod workspace prune-merged`, and `DECAPOD_OBSERVE_CHECKOUT_TIMEOUT_SECS`.

## Release digest contracts (#2642, #2849, #2879)

The CI workflow retains DOCKER_TIMEOUT_WORKFLOW_DIGEST. The live release workflow uses DRAFT_GATED_RELEASE_WORKFLOW_DIGEST (sha256:4fc3154ca0e1a49f21b4ccc9b2d63002ae5f0763903acb1ffeca8313d9d386da) exclusively on the approved release path. The archive probe requires a nonempty adjacent SHA-256 file when both --cargo-toml and --target are supplied. It verifies every supplied sidecar with the existing Python runtime before extraction. Missing target assets stop staging with RELEASE_ARTIFACTS_INCOMPLETE. RELEASE_ARTIFACTS_EMPTY and RELEASE_ASSETS_NOT_VERIFIED stop empty publication and incomplete upload confirmation.

## Plane 4 Witness Integrity/Recovery CLI & `0.206.x` Entrypoint History Contracts (#2885, #2883)

- **Plane 4 witness inspection & forensic quarantine CLI (`#2885`, `src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/witness_store.rs`)**:
  - Adds `decapod state witness inspect [--dir <DIR>] [--format text|json]` (read-only SQLite header + `PRAGMA quick_check`; exits non-zero with `PLANE4_WITNESS_DB_CORRUPT` on `corrupt`/`unreadable`) and `decapod state witness recover [--dir <DIR>] [--quarantine-dir <DIR>] [--force] [--format text|json]` (forensic quarantine preserving original bytes + sidecars + `decapod.witness-quarantine-receipt.v1` + clean `DELETE`-mode reinitialization; refuses healthy replacement with `WITNESS_DB_ALREADY_HEALTHY` unless `--force`).
  - Extends `decapod state status --format json` additively with `plane4_witness_health` (`missing|healthy|corrupt|unreadable`) and `plane4_witness_integrity` (`WitnessDbIntegrityReport`), setting `plane4_witness_count: null` (never `0`) and failing closed on corrupt stores.
  - Extends `decapod system doctor check` (`DB: local-sidecar`), `decapod data database inspect`, `decapod data database verify`, and `decapod data database recover --preserve-original-at <DIR>` to inspect, verify, and forensically recover sidecar Plane 4 `witnesses.db` without returning `limitation: "missing_database"` when `witnesses.db` exists.
  - Public Rust exports in `decapod::core::witness_store`: `WITNESS_DB_LOCK_NAME`, `WITNESS_QUARANTINE_RECEIPT_SCHEMA`, `WITNESS_RECOVERY_REPORT_SCHEMA`, `WitnessDbHealthStatus`, `WitnessDbIntegrityReport`, `QuarantinedSidecar`, `WitnessDbRecoveryReport`, `inspect_witness_db`, and `recover_witness_db`.
- **Published `0.206.x` entrypoint upgrade & history alignment contracts (`#2883`, `src/decapod/core/entrypoint_integrity.rs`, `src/decapod/core/entrypoint_integrity/history.rs`, `src/decapod/core/assets.rs`, `src/decapod/core/historical_entrypoints.rs`)**:
  - `classify_entrypoint_alignment` returns `EntrypointAlignment::StalePin` (and `refresh_entrypoint_metadata` auto-refreshes preserving `<!-- decapod-user-authored-start --> ... <!-- decapod-user-authored-end -->` blocks) for exact published `v0.200.0..=v0.206.2` entrypoints carrying valid release-bound SHA-256 fingerprints, while continuing to return `EntrypointAlignment::Divergent` on tampered bodies or forged fingerprints.
  - `validate_committed_history` (`ENTRYPOINT_COMMIT_DISCIPLINE`) accepts multi-commit consumer branches with earlier commits carrying exact release-bound recognized prior templates (`commit != head` + valid semver + exact SHA-256 fingerprint) while requiring candidate `HEAD` to match the current canonical template.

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

## Public qualification inventory (#2862)

In `docs/conformance` and `docs/research`, a non-null SHA-256 value is 64
lowercase hex digits. A null value leaves the identity unavailable. In the
outcome protocol, `identity_missing` maps a null field's name to its reason.
For session metrics, place `transcript.path` (logical .jsonl or .log name)
and `transcript.sha256` on the run. Hash the original raw file before any
redaction. A summary digest cannot identify a raw transcript.

## Scoped Containment & Recovery Interfaces (#2880)

- **Scoped containment & evidence-bound recovery surface (`src/decapod/core/action_admission/scoped_containment.rs`, re-exported via `decapod::core::action_admission`)**:
  - Schemas: `SCOPED_CONTAINMENT_SCHEMA` (`decapod.scoped-containment.v1`), `CONTAINMENT_READBACK_SCHEMA` (`decapod.containment-readback.v1`), `LOST_REPLY_RECONCILIATION_SCHEMA` (`decapod.lost-reply-reconciliation.v1`), `HELPER_FANOUT_CORRELATION_SCHEMA` (`decapod.helper-fanout-correlation.v1`), `COLD_RECOVERY_BUNDLE_SCHEMA` (`decapod.cold-recovery-bundle.v1`), `CONTAINMENT_QUALIFICATION_SCHEMA` (`decapod.containment-qualification.v1`).
  - Types: `ScopedDispositionKind`, `ScopedContainmentScope`, `RestrictionNarrowing`, `ScopedDispositionRecord`, `DispositionTransitionError`, `NonAuthorizingLifecycleEvent`, `WorkerLifecycleState`, `TransportDeliveryState`, `AdmittedEffectState`, `EvidenceQualificationStatus`, `ConfirmedObservationSnapshot`, `ContainmentReadback`, `InterruptStage`, `TargetEffectObservation`, `DurableOperationState`, `DelayedAcknowledgment`, `StaleAckRejection`, `LostReplyReconciliationAction`, `LostReplyReconciliationVerdict`, `HelperEffectDisposition`, `HelperFanOutTaskEntry`, `HelperFanOutReport`, `EvidenceRecordRef`, `ClassifiedEvidenceRef`, `ColdRecoveryBundle`, `QualificationOutcome`, `ContainmentQualificationCheck`, `ContainmentQualificationReport`.
  - Functions: `validate_restriction_non_enlargement`, `apply_scoped_disposition`, `resolve_effective_disposition`, `build_containment_readback`, `apply_delayed_acknowledgment`, `reconcile_lost_reply_before_replacement`, `correlate_helper_revision_fanout`, and `recover_for_cold_recipient`.

  - `peer.integration.evaluate`: evaluates `PeerContribution[]` (carrying optional `result_id`, `result_status`, `intent_ref`, `base_sha`, `candidate_head_sha`, `supersedes_head_sha`, and `authorized_replacement_ref`) against exact `ComposedCandidate` (`base_sha`, `composed_head_sha`, `composed_tree_sha`, `composed_checks`, `accepted_criteria` with optional `required_results`, `intent_amendments`, and `result_conflict_resolutions`) into an order-invariant `ComposedIntegrationVerdict` with optional `RequiredResultsDiagnostics` (`#2895`).

## Sidecar Verification Lookup Parity (#2868) & `decapod memoria` Sidecar CLI Contracts (#2843)

- **Sidecar verification lookup surface (`#2868`, `src/decapod/core/validation_history.rs`, `tests/unit/core/validation_history_sidecar_tests.rs`)**:
  - `validation_history::lookup_for_target(root, store, sha, target)` and `validation_history::lookup_current_workunit(root, store, binding)` support `[state].backend = "sidecar"` over `refs/decapod/governance/verification` with zero `.decapod/data/decapod.db` dependency.
  - Typed disposition errors emitted when only disposed records match: `TARGET_SCOPED_PROOF_REVOKED`, `TARGET_SCOPED_PROOF_SUPERSEDED` (from `lookup_for_target`), and `WORKUNIT_PROOF_REVOKED`, `WORKUNIT_PROOF_SUPERSEDED` (from `lookup_current_workunit` / `current_workunit_proof`). `lookup` and `lookup_record` continue exposing retained historical receipts while completion applicability remains enforced by `check_sidecar_proof_applicable_for_completion`.
  - Unsupported hosted cloud backends (`[repo].backend = "darkmatter"` / `"cloud"`) continue failing closed with `VALIDATION_HISTORY_BACKEND_UNSUPPORTED`.
- **Sidecar-backed `decapod memoria` CLI JSON contracts (`#2843`, `src/decapod/core/memoria_cli.rs`, `src/decapod/core/sidecar_state.rs`, `tests/memoria_cli_integration.rs`)**:
  - Exports `SidecarStateRepo::list_advisory_entries_local(&self) -> Result<Vec<AdvisoryKnowledgeHit>, DecapodError>`.
  - On sidecar-backed repos (`[state].backend = "sidecar"`), `decapod memoria {init|status|remember|recall|search}` emit `mode: "sidecar_memoria"`, `physical_state_backend: "sidecar"`, `authoritative_writer: "SidecarMemoria"`, `stage: "SidecarAuthoritative"`, and `authority_plane: "advisory_memory"`.
  - `decapod memoria status` / `recall` / `search` report `knowledge_state` (`"missing_sidecar" | "empty" | "pending" | "inaccessible" | "stale" | "populated"`), `sync_state` (`"missing_sidecar" | "local_only" | "synced" | "inaccessible"`), `stale: bool`, `remote_error: Option<String>`, `pending_entry_count`, `active_entry_count`, `revoked_entry_count`, and `superseded_entry_count`, while creating zero `.decapod/data/decapod.db` SQLite files and keeping personal `--store` stores isolated.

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

## Scoped Handoff Pagination, Coverage & Multi-Surface Contracts (#2881)

- **CLI, RPC & MCP handoff query parameters (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/inquisition/handoff.rs`, `src/decapod/core/agent_interop/mcp.rs`, `docs/agent/command-contracts.md`)**:
  - CLI: `decapod inquisition handoff [--dir <PATH>] [--task-id <ID>] [--session-id <ID>] [--environment <ENV>] [--continuation-cursor <CURSOR>] [--max-obligations-per-page <1..=128>] [--format json|text]`.
  - RPC (`inquisition.handoff`) & MCP (`decapod_inquisition_handoff`): additive optional `HandoffInquisitionQuery.{continuation_cursor: Option<String>, max_obligations_per_page: Option<usize>}` (default `DEFAULT_HANDOFF_OBLIGATIONS_PER_PAGE = 128`, hard ceiling `MAX_HANDOFF_OBLIGATIONS_PER_PAGE = 128`; invalid page sizes `< 1` or `> 128` fail closed with `INVALID_PAGE_SIZE`).
- **Additive `PortableContextBundleV2` pagination & 4-way coverage surface (`src/decapod/core/inquisition/handoff.rs`, re-exported via `src/decapod/core/inquisition/mod.rs` & `src/decapod/core/context_bundle.rs`)**:
  - Types & constants: `HandoffCoverageStatus::{Complete, Partial, Unavailable, Denied}`, `HandoffPaginationSummary` (`page_index`, `page_size`, `returned_in_page`, `prior_delivered`, `has_more`, `next_cursor`, `complete_from_zero`, `after_obligation_id`), `HandoffSourceCoverage` (`status`, `backend`, `task_source`, `governance_source`, `obligation_source`, `complete_empty_confirmed`), `DEFAULT_HANDOFF_OBLIGATIONS_PER_PAGE`, `MAX_HANDOFF_OBLIGATIONS_PER_PAGE`, and `run_handoff_inquisition_with_remote_adapter`.
  - Synchronized `InquisitionReceipt.coverage` (`BoundedCoverage` via `finalize_inquisition_receipt_with_coverage`): maps `Complete` -> `TotalsSemantics::Exact`, `Partial` -> `partial_response = true, has_more = true, TotalsSemantics::LowerBound`, `Unavailable` -> `partial_response = true, TotalsSemantics::Unknown, missing_fields: [TypedObservationDiagnostic]`, and `Denied` -> `partial_response = true, TotalsSemantics::Unknown, denial_reasons: [TypedObservationDiagnostic]`. Unconditionally keeps `grants_current_readiness = false`, `authoritative = false`, `read_only = true`, and `transcript_included = false`.
- **Exact read-only lookup & remote/sidecar adapter surfaces (`src/decapod/core/observability_projections/snapshot.rs`, `src/decapod/core/observability_projections/qualification.rs`, `src/decapod/core/dactyl_todo.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/causal_graph.rs`)**:
  - Exports `RemoteReadDiagnosticKind::AccessDenied` (mapped to `DiagnosticCategory::Denied`), `RemoteTaskReadAdapter::read_task_readonly`, `read_task_by_id_readonly_with_remote_adapter`, `DactylTodoStore::get_task_readonly`, `SidecarStateRepo::{get_task_readonly_offline, list_active_readonly_offline}`, `CausalGraphQuery.{focus_task_id, focus_intent_id}`, and `CausalGraph.source_truncated`.
  - Deterministic abstention & denial codes: `TASK_NOT_FOUND`, `TASK_OUTSIDE_CURRENT_PLAN`, `MISSING_INTENT_BINDING`, `AMBIGUOUS_INTENT_BINDING`, `INVALID_CONTINUATION_CURSOR`, `CONTINUATION_SCOPE_MISMATCH`, `STALE_CONTINUATION_CURSOR`, `SQLITE_ACCESS_DENIED`, `SQLITE_SOURCE_UNAVAILABLE`, `SQLITE_QUERY_FAILED`, `GOVERNANCE_ACCESS_DENIED`, `GOVERNANCE_UNAVAILABLE`, `SIDECAR_ACCESS_DENIED`, `SIDECAR_NOT_INITIALIZED`, `SIDECAR_OBLIGATIONS_UNSUPPORTED`, `REMOTE_OBSERVE_ACCESS_DENIED`, `CLOUD_DATASTORE_READBACK_UNAVAILABLE`, and `REMOTE_OBLIGATIONS_UNSUPPORTED`.

## Built-In Offline Constitution & `OVERRIDE.md` Custody Contracts (#2803, #2767, #2832)

- **Build-time & runtime bundling invariants (`Cargo.toml`, `assets/build/compress_constitution.rs`, `src/decapod/core/assets.rs`, `src/decapod/core/extracted_plugins.rs`)**:
  - `BUNDLED_CONSTITUTION_INCLUDED` is `true` and `BUNDLED_CONSTITUTION_NODE_COUNT` equals the admitted node count of `assets/constitution.json` (241); `assets::is_bundled_constitution_enabled()` and `extracted_plugins::is_bundled_constitution_enabled()` share one source of truth and `assets::active_orientation_id()` resolves to `"core/DECAPOD"`.
  - `Cargo.toml` packages `assets/constitution.json` alongside `assets/kernel_orientation.json` and `assets/constitution_directive_ids.json`.
- **CLI/RPC resolved lookup parity (`src/decapod/core/constitution_cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/constitution_provider.rs`, `src/decapod/core/assets.rs`)**:
  - `decapod constitution get <node> --resolved` and `decapod rpc --op constitution.get --params '{"section":"<node>","resolved":true}'` both require a resolved base document (failing closed on missing base nodes with zero override-only fallback), agree on `embedded`, `authority_chain`, and `merged_markdown`, and fall back to the built-in Constitution when an active extension-only Memoria store does not define `<node>`.
- **Handwritten `OVERRIDE.md` preservation & `decapod docs override` validation (`src/decapod/core/assets.rs`, `src/decapod/core/docs_cli.rs`, `src/decapod/lib.rs`)**:
  - Exports `assets::OVERRIDE_BOUNDARY_MARKER`, `assets::is_unmarked_override_content(&str) -> bool`, and `docs_cli::OverrideChecksumStatus::UnmarkedInactive`.
  - `decapod init with` refresh (`scaffold::blend_overrides` -> `assets::render_fenced_override_upgrade`) preserves unmarked `.decapod/OVERRIDE.md` files byte-for-byte and prints an inactive-status notice without mutating the file.
  - `decapod docs override [--force]` validates directive structure via `assets::validate_override_structure` before refreshing or confirming cached checksums, exiting non-zero on `OVERRIDE_DUPLICATE_DIRECTIVE`, `OVERRIDE_MALFORMED_DIRECTIVE`, or `OVERRIDE_UNCLOSED_BODY_FENCE` while keeping the last valid cached checksum intact, and reporting markerless authored files distinctly as inactive with a non-destructive migration hint.
  - Verified end-to-end (241/241 source graph match, offline clean-home CLI/RPC parity, markerless re-init preservation, and malformed directive rejection before cache update) in `tests/slim_kernel_constitution_provider.rs` (`bundled_constitution_matches_the_authored_graph_without_a_provider`, `override_preservation_and_validation_before_checksum_cache_2832`, `offline_clean_home_cli_rpc_constitution_and_override_e2e_2767_2832`).

## Consolidated Surface Reconciliation (Ring-0 `decide_compat`, `decapod-lex-v1` Advisory Budgeting, `#2764` SDK Conformance & OpenResearch)

- **Ring-0 governed decision lineage exports (`src/decapod/core/decide_compat.rs`, `src/decapod/core/decide_compat/governed_lineage.rs`, `#2494`)**: Re-exports `DecisionSession`, `Decision`, `initialize_decide_db`, `start_session`, `record_decision`, `list_decisions`, `get_decision`, `record_material_decision`, `reconstruct_material_decision_lineage`, `record_adopted_decision`, `record_advisory_source_retrieval`, `evaluate_upstream_perturbation`, `record_decision_check_binding`, `record_decision_check_observation`, `DecisionProposalAccount`, `DecisionConsentAttestation`, `GovernedDecisionAdoptionRequest`, `GoverningDecisionStatus`, `CompetingBranchSummary`, `GoverningDecisionResolution`, `DecisionPayloadAvailability`, `DecisionLineageStep`, `DecisionLineageExplanation`, `compute_decision_proposal_digest`, `submit_decision_proposal`, `reject_decision_proposal`, `accept_governed_decision_adoption`, `record_competing_decision_branch`, `archive_decision_payload_preserving_lineage`, `resolve_governing_decision_readonly`, and `explain_decision_lineage_readonly` directly under `decapod::core::decide_compat`.
- **Advisory capsule token budget encoding (`src/decapod/core/docs.rs`, `#2572`, `#2766`)**: `AdvisoryTokenBudgetReport.encoding` reports `"decapod-lex-v1"` via deterministic zero-dependency `estimate_advisory_tokens`, preserving the `budget_advisory` contract without requiring `tiktoken-rs`.
- **Plugin SDK conformance check identifiers (`src/decapod/core/plugin_sdk.rs`, `#2764`, `#2836`)**: Separates offline local conformance (`artifact.sha256_format`) from signed release admission integrity (`artifact.sha256_integrity`).
- **Public OpenResearch verification script (`docs/research/verify_research_packages.py`, `#2856`, `#2857`)**: Validates the public OpenResearch package layout, author contact (`ahr@decapodlabs.ai`), absence of removed companion/disclosure files, and immutable SHA-256 integrity of `Authority_Is_Not_Intelligence.pdf`.

## Reversible Opt-In `context.resolve` Display Projections (#2822)

- **Opt-in `context.resolve` / `context.scope` request parameter (`src/decapod/core/rpc.rs::ContextResolveParams`, `src/decapod/core/context_display.rs::ContextDisplayMode`)**:
  - Adds optional `display_mode: Option<ContextDisplayMode>` (`"default"` | `"compact_json"` | `"one_copy_display"`, omitted by default). Omitting `display_mode` or supplying `"default"` preserves exact existing pretty-printed JSON output across CLI, JSON, RPC, and MCP surfaces. Invalid `display_mode` variants fail closed at param deserialization.
  - `display_mode: "compact_json"` emits single-line whitespace-stripped JSON preserving object key order, number spellings, and string bytes for successful `context.resolve` / `context.scope` replies, falling back to the original reply on errors or ambiguous input.
  - `display_mode: "one_copy_display"` emits `{"display_only":true,"same_reply_copies_destination_source":[[dst,src],...],"reply":{...}}` for eligible successful `standard`/`full` replies when at least one allowlisted identical non-null value (`>= 160` bytes) is shared AND projected bytes are strictly smaller than the compact baseline; otherwise falls back cleanly to compact or original JSON without a `display_only` wrapper. `tier: "minimal"` (#2274) never emits `display_only`.
- **Public Rust reader, verifier, and projection surface (`src/decapod/core/context_display.rs`, re-exported from `src/decapod/core/rpc.rs`)**:
  - Constants: `CONTEXT_DISPLAY_MIN_SHARED_BYTES` (`160`), `CONTEXT_DISPLAY_MAX_INPUT_BYTES` (`524288`), `CONTEXT_DISPLAY_MAX_JSON_DEPTH` (`64`), `CONTEXT_RESOLVE_SAME_REPLY_COPIES`.
  - Types: `ContextDisplayMode`, `ContextDisplayError`, `ContextDisplayFallbackReason`, `ContextDisplayOutcome`, `RenderedContextDisplay`, `ContextResolveReceiptVerification`, `DecodedContextResolveReply`.
  - Functions: `parse_json_value_strict`, `compact_json_preserving_strings`, `eligible_context_resolve_reply`, `project_context_resolve_display`, `expand_context_resolve_display`, `expand_context_resolve_display_str`, `render_context_resolve_display_json`, `is_display_only_projection`, `reject_display_only_for_authority`, `verify_context_resolve_receipt`, and cold independent reader `decode_context_resolve_reply_str`.
  - Submitting a `display_only` envelope to `decapod rpc --stdin` fails closed with `CONTEXT_DISPLAY_NOT_AUTHORITATIVE`.
  - Verified by `tests/context_resolve_display_2822.rs` alongside `tests/context_capsule_rpc.rs`.

## `decapod workspace prune-merged` (`#2845`) & `decapod validate` Slot Coordination (`#2846`) Contracts

- **CLI `decapod workspace prune-merged [--dry-run] [--format text|json]` (`src/decapod/cli.rs::WorkspaceCommand::PruneMerged`, `src/decapod/core/workspace_prune_merged.rs`)**:
  - Exports `PruneMergedClassification` (`eligible_merged`, `skipped_dirty`, `skipped_active_lease`, `skipped_unmerged`, `skipped_current_worktree`, `skipped_externally_owned`, `skipped_unregistered`, `skipped_status_unavailable`, `skipped_base_ref_unavailable`, `skipped_remove_failed`), `PruneMergedEntry`, `WorkspacePruneMergedReport`, `inspect_merged_workspaces`, `prune_merged_workspaces`, and `format_prune_merged_text`.
  - `--dry-run` is read-only and never removes worktrees; apply mode removes only `eligible_merged` entries via `git worktree remove` + `git worktree prune`.
  - Exports `core::todo::ActiveLeaseRef` and `core::todo::list_active_unexpired_lease_refs(store_root: &Path)`.
- **`WORKSPACE_DISK_SPACE_LOW` diagnostic enrichment (`src/decapod/core/workspace_capacity.rs`)**:
  - `AdmissionDiagnostics` additively exposes `eligible_merged_worktrees: usize`, `eligible_merged_reclaimable_bytes: u64`, and `prune_merged_hint: Option<String>` (omitted when zero/`None`), surfacing eligible merged worktree counts and recommending `decapod workspace prune-merged --dry-run` in `WORKSPACE_DISK_SPACE_LOW` errors.
- **CLI `decapod validate [--wait-for-slot] [--max-local-slots <N>]` & environment contracts (`src/decapod/cli.rs::ValidateCli`, `src/decapod/core/validate_slot.rs`)**:
  - Exports `VALIDATE_SLOT_DIR_ENV` (`DECAPOD_VALIDATE_SLOT_DIR`), `VALIDATE_MAX_LOCAL_SLOTS_ENV` (`DECAPOD_VALIDATE_MAX_LOCAL_SLOTS`), `ValidateSlotMetadata`, `ValidateSlotConfig`, `ValidateSlotGuard`, `default_slot_dir`, `parse_max_local_slots_env`, `resolve_slot_policy`, `list_active_slots`, `enter_validation_slot`, and `acquire_slot_blocking`.
  - Rejects `--max-local-slots 0` or invalid `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS` with `INVALID_VALIDATE_SLOT_CONFIG`; bounded wait timeout fails with `VALIDATE_SLOT_TIMEOUT`. All slot wait/observability notices write exclusively to `stderr`, keeping `--format json` `stdout` clean.

## Cold Archived-Task Exact Lookup, Closure Accounting, `decapod data knowledge trace` & A→B→A Decision Governance Contracts (#2811, #2652, #2725, #2737, #2494)

- **Cold archived-task lookup & bounded closure accounting (`src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_backend.rs`, `src/decapod/core/memoria_cloud.rs`)**:
  - Constants & schemas: `TASK_ARCHIVE_INDEX_SCHEMA_VERSION = "decapod.task-archive-index.v1"`, `TASK_ARCHIVE_INDEX_MANIFEST_PATH = "note-data/index/tasks/_manifest.json"`, `DEFAULT_MAX_UNINDEXED_SCAN_SEGMENTS = 16_384`.
  - Additive fields (`#[serde(default)]`): `TaskCompletionReceipt.{migrated_no_proof, decision_binding: Option<TaskDecisionBinding>}`, `ActiveFrontierState.{actual_closed_task_count, seeded_archive_count, migrated_terminal_count}`, and `SidecarStatusReport.{actual_closed_task_count, seeded_archive_count, migrated_terminal_count, frontier_serialized_bytes}`.
  - Public APIs: `TaskDecisionBinding`, `TaskArchiveIndexEntry`, `TaskArchiveIndexManifest`, `ArchivedTaskReadScope`, `ArchivedTaskDisposition`, `ExactTaskLookupMetrics`, `ExactArchivedTaskOutcome`, `ExactArchivedTaskResult`, `TaskArchiveIndexRebuildReport`, `TaskHistoryCompactionReport`, `task_archive_index_path`, `classify_archived_task_disposition`, `SidecarStateRepo::{resolve_archived_task_exact, rebuild_task_archive_index, compact_completed_task_history, record_completed_tasks_batch, complete_task_with_decision_binding}`, and `MemoriaCloudDriver::stage_unattached_commit_with_deletions`.
  - Verified end-to-end (including real candidate `decapod todo get --id <id> --format json`, 10,035 actual closures + 10,000 seeded archives, O(1) 2-object/876-byte cold reads, +8-byte bounded frontier growth, `MMBA0002` compaction, clone/restart/rebuild, restricted non-discoverability, cross-repo isolation, D1 binding retention, and cold prerequisite recovery) in `tests/archived_task_exact_lookup_2811.rs`.
- **Exact advice lineage CLI & review analyzer (`src/decapod/core/observability_projections/source_provenance/knowledge_trace.rs`, `src/decapod/plugins/memoria_bridge.rs`, `src/decapod/cli.rs`, `src/decapod/core/docs_cli.rs`, `docs/agent/command-contracts.md`)**:
  - CLI (`decapod.knowledge-trace.v1`): `decapod data knowledge trace --scope <repo|root> (--item-id <ID> --item-revision <REV> | --decision-record-id <RECORD>) [--repo-id <ID>] [--cursor <CURSOR>] [--limit <N>] [--format json]` — strictly read-only, non-initializing, sessionless, supporting legacy SQLite, project `.decapod/memoria/`, and local `<repo>.decapod` sidecar stores (with zero `decapod.db` creation and zero silent fallback).
  - Public APIs: `knowledge_trace::{TraceQuery, project, analyze_trace_for_review, ItemStageObservation, record_item_application}` (`decapod.knowledge-trace-review.v1`), and `memoria_bridge::{ProjectTraceData, TraceSource, RepoMemoriaStore::trace_source}`.
  - Verified end-to-end across all three routes, non-initialization, no-fallback, presentation separation, support-loss lifecycle, two-hop derivations + withheld-intermediate detection, and plugin review analysis in `tests/knowledge_trace_2737.rs`, `tests/outcome_attribution_replay_2627.rs`, and `tests/semantic_inventory_conformance_2277.rs`.
- **Governed A→B→A decision reversal & lineage contracts (`src/decapod/core/decide_compat.rs`, `src/decapod/core/decide_compat/governed_lineage.rs`, `src/decapod/core/observability_projections/source_provenance.rs`)**:
  - Public types: `AdoptedDecisionStatus::Retired`, `AdoptedDecisionGovernanceMeta`, `AdoptedDecisionRecord.{governance_meta, superseded_by_children}`, `DecisionProposalAccount`, `DecisionConsentAttestation`, `GovernedDecisionAdoptionRequest`, `GoverningDecisionStatus`, `CompetingBranchSummary`, `GoverningDecisionResolution`, `DecisionPayloadAvailability`, `DecisionLineageStep`, and `DecisionLineageExplanation`.
  - Public functions: `compute_decision_proposal_digest`, `submit_decision_proposal`, `reject_decision_proposal`, `accept_governed_decision_adoption`, `record_competing_decision_branch`, `archive_decision_payload_preserving_lineage`, `resolve_governing_decision_readonly`, `explain_decision_lineage_readonly`, `record_adopted_decision_sidecar`, `read_adopted_decisions_sidecar`, `record_decision_check_observation_sidecar`, `read_decision_check_observations_sidecar`, and `source_provenance::project_decision_version_trace_as_of`.
  - Fail-closed codes: `DECISION_TRACE_CONFLICT_UNRESOLVED`, owner-authority refusal, stale predecessor conflict, proposal-digest consent mismatch, reasonless adoption refusal, and replayed decision-ID refusal; verified in `tests/decision_version_trace_2494.rs`.

## Marketplace plugin workflows

`decapod marketplace run <id> observe_delta --operation <name> --params -` reads one JSON value from standard input. Input and serialized RPC size limits apply independently. Inline JSON remains supported. An operation flag on a non-observation method or an envelope naming a different operation fails before dispatch. The host acceptance suite uses an explicitly configured test fixture directory for real binaries.

## Host Marketplace, `SKILL.md` Preview, Governed Plugin Host & Route Table Interfaces (#2765, #2768, #2816, #2803)

- **`decapod ext skill-preview <PATH> [--format json|text]` (`src/decapod/core/plugin_sdk.rs`, `#2765`)**:
  - Exports `EXT_SKILL_PREVIEW_SCHEMA = "decapod.skill-preview.v1"`, `SKILL_DOCUMENT_SCHEMA = "decapod.skill.v1"`, `PluginArtifactState::{ValidAuthorDraft, ConformingDevBuild, AdmittedInstalledRelease}`, `SkillPreviewReport`, `preview_skill_markdown`, `evaluate_readonly_skill_rpc`, and reproducible fixture `assets/fixtures/skill_author_conformance/{SKILL.md,expected_preview.json,expected_rpc_capabilities.json}`.
- **CLI alias, declarative `[plugins]` config, sync, live run & offline receipt verification (`src/decapod/cli.rs`, `src/decapod/core/marketplace.rs`, `#2768`, `#2816`)**:
  - `Command::Marketplace` exposes `visible_aliases = ["plugin", "plugins"]` supporting `search`, `inspect`, `login`, `library`, `restore`, `install`, `update`, `pin`, `status`, `rollback`, `remove`, `logout`, `sync [--repo] [--target <TRIPLE>]`, `run <LISTING_ID> <METHOD> [--params <JSON>] [--operation <OP>] [--worktree <DIR>] [--timeout-ms <MS>]`, and `verify-receipt <RECEIPT_ID>`.
  - `.decapod/config.toml` adds optional `[plugins]` (`ProjectPluginsConfig`: `enabled: Vec<String>`, `pins: BTreeMap<String, String>`, `provider_overrides: BTreeMap<String, String>`, `#[serde(deny_unknown_fields)]`, zero secrets/tokens).
  - Exports `MARKETPLACE_TRUST_ROOTS_FILE_ENV = "DECAPOD_MARKETPLACE_TRUST_ROOTS_FILE"` (optional out-of-repo verifier file; default remains `marketplace::platform_pins() == None` -> `MARKET_ROOTS_UNPROVISIONED`), `PLUGIN_RUN_RECEIPT_SCHEMA = "decapod.plugin-run-receipt.v1"`, `MARKETPLACE_SYNC_SCHEMA = "decapod.marketplace-sync-report.v1"`, `TargetResourceDescriptor`, `OfflinePluginRunReceipt`, `RunReceiptVerificationReport`, `PluginRunOptions`, `PluginRunOutcome`, `MarketplaceSyncReport`, `MarketplaceClient::{install_with_cancel, sync_project_plugins, run_plugin, verify_receipt_offline}`, and `verify_receipt_offline_in_store`.
- **Canonical Operation-to-Replacement Route Table & Ring-0 `govern watcher run` (`src/decapod/core/extracted_plugins.rs`, `src/decapod/core/watcher.rs`)**:
  - Restores Ring-0 CLI `decapod govern watcher run` (`GovernCommand::Watcher(WatcherCli)`).
  - Exports `CANONICAL_ROUTE_TABLE_SCHEMA = "decapod.canonical-replacement-routes.v1"`, `ReplacementDisposition::{Ring0Kernel, OfficialPlugin, ExplicitlyRetired}`, `CanonicalReplacementRoute`, `AlternatePluginRoute`, `ResolvedPluginRoute`, `CANONICAL_REPLACEMENT_ROUTES` (19 audited rows: 10 Ring-0 + 17 extracted + 1 deleted in `PLUGIN_MODULE_CLASSIFICATION`), `resolve_canonical_cli_route`, `resolve_canonical_rpc_route`, `adapt_cli_args_to_plugin_rpc_params`, and `adapt_legacy_rpc_to_plugin_rpc_params`.
  - Explicitly resolves `qa.selective_test_plan` (`official.qa-suite@1.0.0`, default for `decapod qa selective-test`) vs `fleet.plan_selective_tests` (`official.fleet-ops@1.0.0`, selectable via `[plugins.provider_overrides]`), and eliminates all legacy `decapod.plugin.*` hints.

## Local Pre-Push Preflight (#2848) & Release Archive CLI Surface Parity Interfaces (#2849)

When `--docker-image` is set, the verifier passes the caller's numeric UID
and GID to Docker and sets `HOME=/tmp` inside the container (#2910). The
probe uses a writable work directory under that temporary home. Callers
still supply the same archive, platform and expected CLI surface.

- **Local pre-push preflight error codes & module surface (`#2848`, `src/decapod/core/validation_runtime/local_preflight.rs`, `src/decapod/lib.rs`, `docs/agent/error-recovery.md`)**:
  - Deterministic blocker codes: `LOCAL_PREFLIGHT_GOVERNANCE_FAILED` (missing/invalid `.decapod/governance.json` sections `claims`, `sections.plan`, `sections.trajectory`, or stale spec reviews / missing checkpoints) and `LOCAL_PREFLIGHT_FMT_FAILED` (`cargo fmt --all -- --check` failure on changed `.rs` sources).
  - Crate-internal functions: `local_preflight::verify_governance_document_bytes`, `local_preflight::verify_governance_document_file`, `local_preflight::verify_rustfmt_for_changed_paths`, `local_preflight::verify_remote_cli_fast_preflight`, and `local_preflight::check_remote_pre_push`.
  - `decapod validate --format json` fast-fail structural responses preserve `"publication_ready": false`, `"fast_fail_structural_gate": true`, and surface the exact blocker code (`LOCAL_PREFLIGHT_GOVERNANCE_FAILED` / `LOCAL_PREFLIGHT_FMT_FAILED` / `STALE_SPECS_MANIFEST` / `STALE_SPEC_REVIEW`) in `readiness.blockers[0].code`.
- **Release CLI surface parity verifier CLI & receipt schema (`#2849`, `assets/tools/verify_release_cli_parity.sh`, `src/decapod/core/readiness_profile.rs`)**:
  - CLI: `bash assets/tools/verify_release_cli_parity.sh (--archive <path> | --binary <path>) [--expected-version <semver>] [--cargo-toml <Cargo.toml>] [--source-cli <src/decapod/cli.rs>] [--reference-binary <ci-decapod>] [--require-subcommand <cmd>]... [--target <triple>] [--docker-image <image>] [--docker-platform <plat>] [--json-out <path>]`.
  - Structured receipt schema (`decapod.release-cli-parity.v1`): `schema`, `status` (`pass`|`fail`), `target`, `observed_version`, `expected_version`, `checked_subcommands_count`, `checked_subcommands`, `missing_subcommands`, `capabilities_count`, `subsystems_count`, `reference_compared`, `errors`.
  - Fail-closed stderr diagnostic prefix: `RELEASE_CLI_PARITY_FAILED: ...` (covering `version_mismatch`, `capabilities_invalid_json`, `capabilities_subsystem_parity_mismatch`, `capabilities_parity_mismatch`, `missing_subcommands`).
  - Controller workflow digest constant: `readiness_profile::RELEASE_CLI_PARITY_WORKFLOW_DIGEST = "sha256:4a573ff0e848cd659d5a7136e7efb3d2f869a5eeaf9c7d49e987e9b2de1e85cc"` (path-bound to `.github/workflows/release.yml`, paired with `release-images.yml`, matching `tests/fixtures/release-cli-parity-2849.yml`).

### Public Documentation, Everyday Prompts & Human/Agent Interface Boundary (#2668, #2828)

- **Human-facing onboarding, everyday prompts & FAQ (`README.md`, `docs/book/src/{index,quickstart,introduction,mental-model}.md`, `docs/book/src/workflows/{single-agent,multi-agent,clean-clone-continuity}.md`, `docs/book/src/concepts/{intent,interoperability,agent-first,faq}.md`)**: Restrict human CLI instructions to binary installation (`brew install DecapodLabs/tap/decapod`, `cargo binstall decapod`, `cargo install decapod --locked`, `nix profile install github:DecapodLabs/decapod`, optional `brew install decapodlabs/tap/darkmatter && darkmatter`), everyday user prompts (`use decapod in this repo`, `what can Decapod do in this repo?`, `configure Decapod to respect [project constraint]`, `show me what was verified and what remains`, `continue this work with my other agent`, `if a capability is missing, prepare a reproducible GitHub issue for my review`), and independent plain-file Git/`jq` inspection. All `decapod <subcommand>` operational contracts remain strictly on the agent-facing reference surface (`AGENTS.md`, `docs/agent/*.md`, `docs/book/src/reference/cli.md`), while preserving `tests/doc_alignment.rs` adapter-boundary assertions (`decapod mcp serve|schema|config`, `decapod a2a card|handoff|serve|send`, `hosted A2A task server`, `Cooperative host hooks`) and `tests/docs_manifest_parity.rs` chapter parity.
- **Canonical intent & right-to-leave anchors**: `docs/book/src/concepts/intent.md` opens with the four verbatim canonical intent paragraphs; `README.md`, `docs/book/src/concepts/interoperability.md`, and `docs/book/src/workflows/clean-clone-continuity.md` link `https://decapodlabs.ai/#right-to-leave` and document mid-task failed-check clean-clone recovery and its authority/verification limits.

## Public Documentation Selective-Disclosure Contract & Test Surface (`feat_01maw3st295xprdf`)

- **Preserved CLI, RPC, and runtime interfaces**: Zero changes to `decapod` CLI commands, RPC operations, wire protocols, or Cargo dependencies; legacy compatibility env var documentation (`DECAPOD_PROPODUS_API_URL`) and Darkmatter read-only snapshot verification (`decapod houseboat verify-darkmatter-snapshot`) remain intact.
- **Selective-disclosure doc alignment test (`tests/doc_alignment.rs::test_public_docs_selective_disclosure_boundary`)**: Enforces absence of restricted private-repository URLs/issue links and internal doctrine markers across `README.md`, `docs/agent/*.md`, `docs/book/src/**/*.md`, `docs/datastore-v2/*.md`, `docs/encoding-compatibility.md`, `docs/security-assurance-matrix.md`, and `docs/architecture/*.md`, paired with synthetic restricted negative controls and legitimate public technical positive controls.
- **Synchronized encoding-compatibility assertion (`tests/datastore_encoding_compat_1937.rs`)**: Asserts that `docs/encoding-compatibility.md` preserves `DecapodLabs/dactyl#146`, neutral hosted service boundary wording, and logical-parity semantics without private repository issue links.

## Work-Claim, Prerequisite Readiness & Sidecar Commit-Bound Proof Contracts (#2479, #2781)

- **Work-claim & dependency readiness schemas (`src/decapod/core/fleet_coord.rs`, `src/decapod/core/work_claim.rs`)**:
  - `DependencyReadinessState` adds `Unobserved` (`"unobserved"`), `DependencyReadiness::unobserved()` constructs the non-ready unobserved sentinel, and `DependencyReadiness.state` rejects omitted-state JSON payloads during deserialization.
  - `WorkClaimStatus` adds `Unknown` (`"unknown"`); `WorkClaim` additively exposes `attempt_known`, `task_revision`, `lease_generation`, `lease_lifecycle`, and bounded `verification_details` (`VerificationDetails`, `RecordedResult`, capped at 32 entries with sensitive command details redacted). Both `"done"` and `"completed"` normalize identically; `"revoked"` and `"superseded"` validation statuses project as `WorkClaimValidationStatus::Stale`.
  - Torn mid-read observations across SQLite `PRAGMA data_version` or sidecar frontier/lease/governance refs fail closed with `WORK_CLAIM_OBSERVATION_CHANGED`.
- **Task completion receipt & binding requirement selectors (`src/decapod/core/state_backend.rs`, `src/decapod/core/sidecar_state.rs`)**:
  - `TaskCompletionReceipt` additively serializes `verification_status`, `validated_commit_sha`, `validation_record_id`, `validation_record_digest`, `repository_identity`, `requirement_rule_id`, `requirement_version_id`, and `proof_revision` (`skip_serializing_if` when absent/zero) with helpers `is_archived()`, `is_claimed_only()`, and `has_commit_bound_proof()`.
  - `TaskRequirementSelector::from_tags` parses `req:in_force:<rule_id>` and `req:pinned:<rule_id>@<version_id>` tags; `RequirementVersionRecord` (`RequirementVersionStatus::{Draft, Effective, Superseded, Revoked}`) records requirement transitions on `refs/decapod/governance/requirements`.
  - `SidecarStateRepo` exposes `push_governance_stream`, `append_validation_history_event`, `list_validation_history_events`, `record_requirement_version`, `effective_requirement_version`, `seed_migrated_archived_ids`, and crate-internal coherent snapshot/CAS helpers (`load_frontier_with_oid`, `task_from_frontier_checked`, `load_completed_tasks_for_ids_at_oid`, `complete_task_with_provenance`, `repair_completed_task_proof`).
- **Sidecar validation history & governed completion custody (`src/decapod/core/validation_history.rs`, `src/decapod/core/todo_state.rs`, `src/decapod/core/todo.rs`)**:
  - `validation_history::{finish_archive, verify_task_binding_current, lookup, lookup_record, latest_candidate_for_task, latest_integrated_candidate_for_task}` support sidecar repositories (`history_uses_sidecar`), alongside `ValidationProofDisposition`, `SidecarProofDispositionInput`, `SidecarProofStatus`, `revoke_sidecar_validation_proof`, `supersede_sidecar_validation_proof`, `evaluate_receipt_proof_applicability_local`, and `check_sidecar_proof_applicable_for_completion`.
  - `todo_state::{capture_validation_binding_state, check_validation_binding_state, capture_requirement_binding_state, ensure_validation_lease_ttl_state}` enforce active authoritative exclusive lease custody and fail fast with `DETACHED_VALIDATION_AUTHORITY` when lease authority is detached.
  - `todo_state::complete_task_state` (invoked by both CLI `todo done` and RPC `complete_task_for_rpc`) requires `--validated --commit <full-40-hex-sha>` backed by verified canonical validation history (`VALIDATION_HISTORY_TASK_STALE` / `COMMIT_PROOF_REQUIRED` on missing/mismatched/revoked/superseded/cross-repo proof, `TASK_ARCHIVED_REQUIRES_HISTORY` on archived repair), checks prerequisite readiness inside atomic CAS, and never fabricates synthetic `"sha256:state-validated:..."` digests.

## Bounded Material Git Query Diagnostics (#2817), Layer B Contract-Transition CLI/Schemas (#2818) & Go Verifier Scoping (#2821)

- **Native-proof Git query timeout constants & diagnostics (`#2817`, `src/decapod/core/native_proof.rs`)**:
  - `METADATA_GIT_QUERY_TIMEOUT = 60s`, `MATERIALIZATION_GIT_QUERY_TIMEOUT = 300s`, `GitQueryClass::{Metadata, Materialization}`, and `classify_git_query(args)` classify metadata vs heavy materialization Git subprocesses while clamping every timeout to `Budget::remaining()`.
  - Failed/timed-out bounded Git queries emit `"bounded material Git query failed: <Termination> (subcommand='<args[0..2]>', class=<metadata|materialization>, exit=<code?>, elapsed_ms=<ms>, timeout_ms=<ms>)"` with `io::ErrorKind::TimedOut` on timeout and `io::ErrorKind::Interrupted` on cancellation.
- **Layer B contract-transition CLI, environment & schema contracts (`#2818`, `src/decapod/core/repository_profile.rs`, `src/decapod/core/repository_policy_approval.rs`, `src/decapod/plugins/policy.rs`, `src/decapod/core/validation_runtime.rs`)**:
  - Scope & schemas: `CONTRACT_TRANSITION_SCOPE = "repo.pr-readiness.v1.contract-transition"`, `CONTRACT_TRANSITION_SCHEMA = "decapod.dual-root-contract-transition.v1"`, `CONTRACT_TRANSITION_APPROVAL_SCHEMA = "decapod.dual-root-contract-transition-approval.v1"`, `CONTRACT_TRANSITION_APPROVAL_ENV = "DECAPOD_CONTRACT_TRANSITION_APPROVAL"`.
  - Public types re-exported from `decapod::core::repository_profile`: `RetiredVerifierEntry`, `DualRootContractTransitionPayload`, `SignedContractTransitionApproval`, `PreparedContractTransitionSubject`, and `VerifiedContractTransition`.
  - CLI (`decapod govern policy contract-transition`):
    - `prepare --path <PATH>... --reason <REASON> [--format text|json]` (read-only subject & replacement SHA-256 computation; grants no authority).
    - `sign --key-id <ID> --private-key <EXTERNAL_PK8> --path <PATH>... --reason <REASON> [--expires-in-seconds 3600] [--output <PATH>] [--format json|text]` (human owner offline Ed25519 signer; rejects in-repo keys, untrusted keys, and agent/self principals).
    - `consume (--receipt <PATH_OR_JSON> | --github-pr <N> | --cloud-decision-id <UUID> | --cloud-lookup) [--path <PATH>...] [--reason <REASON>] [--format text|json]` (persists verified 5-way separated `ConsumedTransitionReceipt` with `contract_transition` payload in SQLite or Memoria sidecar).
    - `status [--format text|json]` (read-only inspection of active verified vs rejected persisted transitions for current `accepted_base_sha`/`HEAD`).
  - Evidence artifacts: `dual-root-contract-transition.json` (`decapod.dual-root-contract-transition-evidence.v1`), Pass 1 `dual-root-base-<N>.diagnostic.json` (`retired_verifier_paths`, `contract_transitions`, `rejected_contract_transitions`), and `completion/native-readiness-receipt.json` (`dual_root_contract_transitions`, bound inside `receipt_hash`).
  - Fail-closed error codes: `CONTRACT_TRANSITION_SELF_APPROVAL_DENIED`, `CONTRACT_TRANSITION_AUTHORITY_INVALID`, `CONTRACT_TRANSITION_BASE_MISMATCH`, `CONTRACT_TRANSITION_DIGEST_MISMATCH`, `CONTRACT_TRANSITION_FORBIDDEN_PATH`, `CONTRACT_TRANSITION_SIGNATURE_INVALID`, `CONTRACT_TRANSITION_UNTRUSTED_SIGNER`, `CONTRACT_TRANSITION_EXPIRED`, `CONTRACT_TRANSITION_UNSAFE_KEY_PATH`, `CONTRACT_TRANSITION_REASON_INVALID`.
- **Go package-selector & dual-root scoping contract (`#2821`, `src/decapod/core/repository_profile.rs`)**:
  - `missing_legacy_runner_entries` and `intact_accepted_commands` admit Go recursive package selectors (`./...`, `...`, `<dir>/...`, `./<dir>/...`) whenever any declared prefix `<dir>` exists at `accepted_base_sha`.
  - `collect_suite_runner_changed_test_paths` overlays only `is_test_suite_file_path` files (including `*_test.go` and `testdata/*`) for mixed package directories while keeping full directory overlays for dedicated `tests/`/`test/`/`scripts/`/`tools/` roots.

## Sidecar Post-Transition Activation & `system migrations` Contract (`#2725`, `src/decapod/core/migration.rs`, `src/decapod/lib.rs`, `tests/state_backend_e2e.rs`)

- **`decapod activate` & `decapod system migrations --format json` on sidecar repos**:
  - When a sidecar-backed repository holds a prior-version `.decapod/managed/version_counter.json` (e.g., `"0.205.0"` under a newer Decapod binary), read-only `decapod system migrations --format json` reports `action_required = true`, `reason_codes = ["VERSION_TRANSITION_PENDING"]`, and `database_present = false` without creating `.decapod/data/decapod.db` or modifying `version_counter.json`.
  - Running `decapod activate` invokes `migration::record_sidecar_version_transition(&decapod_root_path)`, advances `version_counter.json` to `env!("CARGO_PKG_VERSION")` (incrementing `version_count` once), emits `decapod.activate: ok`, creates zero `.decapod/data/decapod.db`, and preserves active task claims and bound worktrees.
  - Consecutive repeated read-only `decapod system migrations --format json` inspections report `action_required = false`, `status = "ok"`, empty `reason_codes`, stable `version_count`, no `decapod activate` instruction, and zero `decapod.db`.
  - Presence of any legacy SQLite database (`decapod.db` or `LEGACY_LOCAL_DATABASES` in `.decapod/data/`) continues emitting `LEGACY_DATABASES_PRESENT` with `action_required = true`, and corrupt/symlinked `version_counter.json`, `applied.json`, or `catalog.json` continues emitting `*_INVALID` / `*_UNAVAILABLE` while causing `decapod activate` to fail closed without overwriting corrupt bytes.
- **Public & crate-internal interfaces**:
  - Exports `core::migration::record_sidecar_version_transition(decapod_root: &Path) -> Result<MigrationReport, DecapodError>` and crate-internal `core::todo::is_mutating_command(&TodoCli) -> bool`.
  - Verified by `core::migration::tests::record_sidecar_version_transition_advances_once_without_sqlite_and_fails_closed_on_corruption`, `tests/state_backend_e2e.rs::sidecar_post_transition_activate_clears_version_pending_without_sqlite_and_preserves_warnings`, and `tests/trajectory_cli.rs` (10/10).

## Container policy refs for local validation (#2785)

A local validation command can read `refs/heads/<configured-base>:.decapod/config.toml` and resolve that branch to a commit in the isolated policy view. The corresponding `refs/remotes/origin/<configured-base>` and detached HEAD name that same commit. No extra CLI flag or remote is needed.

## Provisional Lease Reconciliation CLI & Spec-Review Diagnostic Contracts (#2801, #2658)

- **`decapod state reconcile-leases [--dir <DIR>] [--format {text,json}]` (`src/decapod/cli.rs::StateCommand::ReconcileLeases`, `src/decapod/lib.rs`, `src/decapod/core/sidecar_state.rs::SidecarStateRepo::reconcile_provisional_leases`)**:
  - Reconciles all local `refs/decapod/provisional/leases/*` refs against the configured remote CAS, promoting winners to `LeaseAuthority::RemoteCasAuthoritative`, deleting reconciled provisional refs, and returning a structured `ProvisionalReconcileReport` (`promoted`, `conflicts`) in JSON or human-readable text.
  - Authoritative online `claim_task` and `release_lease` / `release_task_by_actor` (`LeaseAuthority::RemoteCasAuthoritative`) automatically delete any stale local `refs/decapod/provisional/leases/<task-id>` ref for the same task.
  - `PROVISIONAL_LEASE_UNRECONCILED` errors in `src/decapod/core/validate.rs` and `src/decapod/core/sidecar_state.rs` direct operators to run `decapod state reconcile-leases`.
- **`STALE_SPEC_REVIEW` diagnostic payload (`src/decapod/core/project_specs.rs::{evaluate_spec_materiality, verify_publication_spec_reviews, compute_diff_fingerprint}`)**:
  - `STALE_SPEC_REVIEW` error strings include `base_ref=<ref>; head_ref=<ref|WORKTREE>` alongside `observed_diff_fingerprint`, `reviewed_diff_fingerprint`, `observed_code_fingerprint`, `reviewed_code_fingerprint`, `observed_spec_hash`, and `reviewed_spec_hash`.
  - `compute_diff_fingerprint` excludes `.decapod/managed/governance-document.lock` and `.decapod/generated/` in addition to `.decapod/governance.json`, `.decapod/managed/.manifest.json`, and `.decapod/managed/specs/*`.

## Remote knowledge revision (#2795)

`decapod cloud knowledge-ref [REFERENCE]` defaults to `refs/heads/main`. Short names designate branches. Fully qualified names must identify a branch or tag. The JSON fields are `project`, `ref`, `oid` and `generation`. The OID names the ref target, including an annotated tag object when applicable.

### Docker lifecycle build time (#2642)

The workspace-lifecycle-docker job retains the same check identifier and invokes the existing source CI profile. Its outer deadline is 25 minutes. The Docker test still opts in explicitly and uses the exact ignored test selector. Only the reviewed successor on .github/workflows/ci.yml may use the new allowance. The active workflow remains at 15 minutes in this controller change.

## Context selection under a token limit

When context.resolve receives advisory_token_budget as a nonnegative integer, selection.advisory_tokens reports encoding, policy, budget, used and by_fragment. It counts each selected advisory excerpt once, even when the response includes copies. The resolver skips whole excerpts that exceed the remaining allowance and records advisory_token_budget in excluded_counts. Omit the parameter to preserve the original wire format.

## Spec review during accepted merges (#2658)

Finish resolving and staging all conflicting paths before reviewing specs in a pending merge of the accepted base. The live comparison rejects an unresolved index. A committed comparison ignores pending worktree merges. No new option or approval is required.

## First sidecar publication and completion reads (#2800)

An explicit `todo list` filter for done, completed or archived tasks refreshes remote control refs before reading completion receipts. A prior claim may have populated the read cache just before another client completed the task. Ordinary frontier reads retain the configured coalescing interval.

## Sidecar task lease conflicts (#2799)

When another agent holds an active task lease, the state backend returns `status: conflict` for `todo claim --format json`. The result includes `blocking: true`, `authority_granted: false`, `assigned_to`, `lease_generation` and the existing `TASK_LEASE_HELD` message. Clients can read the owner without parsing the message.

## Sidecar `todo.claim` & `todo.release` Conflict Payload Parity (`src/decapod/core/todo_state.rs`, `tests/state_backend_e2e.rs`)

- **Legacy SQLite conflict-envelope parity (`claim_task_state`, `release_task_state`)**:
  - A blocked `todo claim` reports `status = "conflict"`, mode, conflict class (`exclusive_task` or `shared_resource`), task ID, status, scope and message. The result sets `blocking = true` and `authority_granted = false`. For an active task lease, `assigned_to`, `lease_generation`, `lease_expires_at` and `lease_state = "active"` describe the refusal. On a resource or CAS error, optional task metadata provides context only. Never infer the resource owner from the task holder.
  - When a non-holder invokes `decapod todo release --id <id> --format json` against an actively leased sidecar task (`TASK_LEASE_HELD:`), `release_task_state` likewise populates `result.assigned_to` alongside `status = "conflict"` and `reason = "not_assignee"`.
  - Verified end-to-end by `tests/state_backend_e2e.rs::sidecar_competing_todo_claim_conflict_reports_assigned_to_and_lease_metadata`.

## Typed password scans in large files (#2814)

Gatekeeper reports the line of the initializer value in the original file. It measures offsets in bytes so that Unicode text before a declaration does not shift source attribution.

## Git discovery during journal updates (#2805)

Outside a Git repository, main-root discovery reports the existing repository error. State target resolution still validates the configured path and remote with no inferred origin. Linked worktrees and subdirectories resolve through Git.

## Tier 1 Legacy Rip-Out Interface Contracts (#2803)

- **Cargo features & dependencies (`Cargo.toml`, `Cargo.lock`, `MODULE.bazel.lock`)**:
  - `legacy-bundled-plugins`, `bundled-constitution`, and `tiktoken-rs` are permanently removed from `Cargo.toml` (only `default = ["supabase-cloud"]`, `build-tools = []`, `cloud = []`, and `supabase-cloud = ["memoria-core/data-handler-supabase"]` remain).
- **Build-time & runtime constants (`assets/build/compress_constitution.rs`, `src/decapod/core/extracted_plugins.rs`)**:
  - `BUNDLED_CONSTITUTION_INCLUDED` is permanently `false` and `BUNDLED_CONSTITUTION_NODE_COUNT` is permanently `0`.
  - `extracted_plugins::is_legacy_bundled_plugins_enabled()` and `extracted_plugins::is_bundled_constitution_enabled()` permanently return `false`; `diagnose_extracted_cli_args` and `diagnose_extracted_rpc_op` unconditionally return typed `OPTIONAL_PLUGIN_NOT_INSTALLED` diagnostics with `rollback_command = "decapod plugin install <plugin_id>"` and `cargo_feature: None` across all 18 extracted modules.
- **Mandatory offline one-shot watcher observation vs extracted extended watcher commands (`src/decapod/core/watcher.rs`, `src/decapod/core/extracted_plugins.rs`, `tests/watcher_core_2803.rs`)**:
  - `decapod govern watcher run` remains built into the slim kernel on plugin-free installations, executing read-only VCS/health/archive probes against clean repos, linked worktrees, and detached HEADs, failing closed (`WATCHER_PROBE_FAILED`) on real probe errors without fabricating events, and emitting the canonical `watcher.run` event so `decapod govern health summary` reports `"watcher_stale": false` against unchanged `assets/tools/source_ci/health.sh`.
  - Extended `decapod govern watcher <subcommand>` invocations (anything other than `run` / `--help`) continue to return `OPTIONAL_PLUGIN_NOT_INSTALLED` for `decapod.plugin.watcher` without disabling core validation.
- **Retained Bazel `selective-plugins` test targets (`tests/plugins/{aptitude,decide,internalize}.rs`)**:
  - Verified without feature flags against `decapod::core::extracted_plugins::diagnose_extracted_cli_args` (`code == "OPTIONAL_PLUGIN_NOT_INSTALLED"`, `historical_data_preserved == true`).

## Immutable Memoria Constitution Provider Interfaces (`src/decapod/core/constitution_memoria.rs`, #2767)

- **Environment & host-local path contract**:
  - `CONSTITUTION_HOME_ENV = "DECAPOD_CONSTITUTION_HOME"` (defaults to `$HOME/.local/decapod/constitution`), resolved and validated outside source repositories and `<repo>.decapod` sidecars by `resolve_constitution_store_home`.
  - Staging directory: `resolve_constitution_staging_root(store_home)` -> `<parent>/.constitution-staging/<rev>-<nonce>`.
- **Signed corpus manifest & store state schemas**:
  - `CONSTITUTION_CORPUS_MANIFEST_SCHEMA = "decapod.constitution.memoria-corpus.v1"` (`ConstitutionCorpusManifest`: `store_id`, `canonical_revision`, `tree_oid`, `content_digest_sha256`, `schema_version`, `compat_min`, `compat_max`, `release_version`, `provider_id`, `provider_release_digest_sha256`, `node_count`, `declared_scopes`, `data_only`, `grants_readiness`, `signer_public_key_hex`, `signature_hex`).
  - `CONSTITUTION_STORE_STATE_SCHEMA = "decapod.constitution.memoria-store-state.v1"` (`ConstitutionStoreState` persisted atomically at `<store_home>/state.json` alongside bare Git repo `<store_home>/repo.git`).
- **Project pinning & CLI/API contracts (`src/decapod/core/constitution_provider.rs`, `src/decapod/core/constitution_cli.rs`, `docs/agent/config-schema.md`)**:
  - `.decapod/config.toml` `[constitution]` (`ConstitutionProviderConfig`) supports `provider_id`, `pinned_version`, `pinned_revision` (40/64-hex Git OID), `pinned_content_digest`, `store_id`, `required`, and `declared_scopes`.
  - `ConstitutionContentSource::MemoriaConstitutionStore`, `ConstitutionProvenance.{canonical_revision, store_id}`, and `ConstitutionProviderStatus.{canonical_revision, store_id, store_path}` expose revision-pinned provenance.
  - CLI adds `decapod constitution links <NODE> [--edge-kind <KIND>] [--format text|json]` alongside `get`, `list`, `search`, and `provider status`, all backed by `ReadOnlyConstitutionStore` when active.
  - Rust lifecycle APIs: `convert_constitution_json_to_memoria_repo`, `ReadOnlyConstitutionStore::{open_pinned, get_doc, list_ids, query_links, search, resolve_mandatory_applicability, provenance_receipt}`, `stage_and_activate_corpus`, `rollback_active_corpus`, `restore_corpus_revision`, `revoke_corpus_revision`, `uninstall_active_corpus`, `admit_active_revision`, and `verify_historical_revision` (`HistoricalVerificationReceipt`).

## Slim Local Kernel & Constitution Content Provider Interfaces (#2766, #2767)

- **Cargo feature & build contracts (`Cargo.toml`, `docs/architecture/kernel-slimming-baseline.md`)**:
  - Default features remain `["supabase-cloud"]` (zero `tiktoken-rs`, zero bundled `assets/constitution.json`, 9 mandatory kernel plugin modules, 9 advertised subsystems in `capabilities --format json`).
  - Opt-in reversible legacy compatibility features: `legacy-bundled-plugins = ["dep:tiktoken-rs"]` and `bundled-constitution = []`.
- **Kernel orientation & provider configuration interfaces (`src/decapod/core/assets.rs`, `src/decapod/core/constitution_provider.rs`, `src/decapod/cli.rs`, `docs/agent/config-schema.md`)**:
  - `assets::KERNEL_ORIENTATION_ID = "core/KERNEL_ORIENTATION"`, `assets::kernel_orientation_version()`, `assets::kernel_orientation_sha256()`, `assets::active_orientation_id()`, `assets::is_bundled_constitution_enabled()`, `assets::bundled_constitution_node_count()`.
  - `.decapod/config.toml` optional `[constitution]` (`ConstitutionProviderConfig`, omitted when default): `provider_id`, `pinned_version`, `pinned_content_sha256`, `required`, `plugin_path`.
  - CLI & RPC surfaces: `decapod constitution provider status [--format json|text]`, RPC `constitution.provider.status`, `constitution.kernel_orientation`, `decapod constitution get core/KERNEL_ORIENTATION`, MCP resource `decapod://constitution/core/KERNEL_ORIENTATION` (`docs/agent/mcp.md`, `docs/book/src/concepts/mcp.md`), and updated `docs/agent/command-contracts.md` reflecting only kernel-backed root commands.
- **Compiled Constitution provider protocol (`decapod.plugin.rpc.v1`, `src/decapod/core/extension_sdk.rs`, `src/decapod/core/constitution_provider.rs`)**:
  - Read-only plugin RPC methods: `constitution.info`, `constitution.list`, `constitution.get`, `constitution.search`, `constitution.links`.
  - Lifecycle APIs: `install_or_upgrade_provider`, `rollback_provider`, `revoke_provider`, `uninstall_provider`, `provider_status`, `resolve_provider_for_repo`, `resolve_doc_for_repo`, `list_docs_for_repo`, `search_docs_for_repo`, `links_for_repo`.
  - Typed fail-closed codes: `CONSTITUTION_PROVIDER_LOOSE_FILE_FORBIDDEN`, `CONSTITUTION_PROVIDER_UNSIGNED_OR_INVALID`, `CONSTITUTION_PROVIDER_REVOKED`, `CONSTITUTION_PROVIDER_PIN_MISMATCH`, `CONSTITUTION_PROVIDER_MISSING`, `CONSTITUTION_PROVIDER_DATA_ONLY_VIOLATION`, `CONSTITUTION_NODE_NOT_AVAILABLE`.
- **Extracted optional-plugin diagnostics & historical read-only compat (`src/decapod/core/extracted_plugins.rs`, `src/decapod/core/decide_compat.rs`)**:
  - Exports `PLUGIN_MODULE_CLASSIFICATION` (all 28 modules), `diagnose_extracted_cli_args`, and `diagnose_extracted_rpc_op`, returning `OPTIONAL_PLUGIN_NOT_INSTALLED` (for the 18 extracted modules) and `DEPRECATED_COMMAND_REMOVED` (for removed `heartbeat`).
  - Exports read-only SQLite provenance readers `decide_compat::{AdoptedDecisionRecord, MaterialDecisionRecord, LessonRegressionBinding, read_adopted_decisions_readonly, read_material_decisions_readonly, read_lesson_regression_bindings_readonly}` for offline historical replay.

## Completion, proof and current custody (#2479, #2781, #2596)

`todo done` on the state backend records a claim. Explicit proof requests (`--validated`, `--commit`, `--artifact`) return `VALIDATION_HISTORY_BACKEND_UNSUPPORTED` without completing the task. A completed ID without proof yields `proof_blocked` for a dependent task. A work claim without an observed graph reports dependency readiness `unobserved` (#2482). Rust consumers matching all states must handle that case. This is also the default for omitted graph data. Both `done` and `completed` require applicable proof for a complete claim.

## Local setup and lease handoff (#2755, #2589, #2780)

`fleet handoff-compile` and `fleet handoff-verify` return `HANDOFF_LEASE_FENCE_INVALID` for zero or exhausted source generations. The last valid transition ends at 4294967295. `init with --dry-run` reports planned .bak paths without claiming initialization. Reconcile an existing backup before replacing that entrypoint. Setup refuses non-regular entrypoints. `workspace storage --json` includes `disk_floor` with the base commit, source, floor and available bytes, or null when unavailable.

## Cloud Crate-Graph Inversion & Unified Memoria Cloud Interfaces (`#2725` Part 2)

- **Dependency & re-export boundary (`Cargo.toml`, `src/decapod/lib.rs`, `assets/tools/cascade-upgrade-deps.py`, `tests/release_dependency_policy.rs`)**:
  - `Cargo.toml` forbids a direct `[dependencies]` entry for `dactyl-db` (verified by `tests/release_dependency_policy.rs::dactyl_release_uses_registry_version_and_matching_lockfile`) and requires `memoria-core = { version = "=0.5.0", features = ["cloud-dactyl", "data-handler-sqlite", "data-handler-neon"] }` plus `supabase-cloud = ["memoria-core/data-handler-supabase"]`.
  - `decapod` exports `pub use memoria_core::data_handler;` and `pub use memoria_core::data_handler as dactyl_db;` at the crate root; downstream/test callers reference `memoria_core::data_handler::*`.
  - `assets/tools/cascade-upgrade-deps.py` (`v2`) updates `memoria-core` directly in `Cargo.toml` (`DIRECT_CARGO_TOML_DEPS = ("memoria-core",)`), runs `cargo update -p memoria-core`, and keeps both `memoria-core` and transitive `dactyl-db` lockfile SHA-256 pin assertions synchronized in `tests/release_dependency_policy.rs` and the bounded upstream pin block below.
- **Memoria Cloud driver & wire contract (`src/decapod/core/memoria_cloud.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/state_runtime.rs`)**:
  - Exports `MEMORIA_OBJECT_STORE_SCHEMA_VERSION` (`"memoria.object-store.v1"`), `validate_cloud_origin_uri` (rejecting empty, non-`http(s)`, whitespace-containing, and credential-bearing `user:pass@host` URIs), `resolve_darkmatter_identity`, `DecapodCloudRpcTransport` (`#[cfg(feature = "supabase-cloud")]`), `InMemoryCloudWireTransport`, `MemoriaCloudDriver::{new, with_error_slot, open_for_project, resolve_ref, list_refs_with_oids, read_blob, stage_unattached_commit, execute_multi_ref_cas, commit_files_to_ref, query_indexed_records, append_ledger, stream_ledger, seal_chunked_archive, read_reassembled_archive}`, `build_glacier_lookup_row`, and test-registry registration helpers (`register_test_backend`, `unregister_test_backend`).
  - Exports `SidecarStateRepo::{open_cloud_memoria, is_cloud_memoria, requires_git_gates, cloud_driver}`, `state_runtime::{is_memoria_backed_project, is_memoria_backed_store_root, open_memoria_state_for_project, open_memoria_state_for_store}`, `DbBroker::is_memoria_backed`, and `cloud_client::record_rejected_credential_for_identity`.
  - `container_signer` admits `cloud-memoria-write`, `cloud-memoria-read`, `propodus_memoria_write_v1`, and `propodus_memoria_read_v1` over the signed DPoP proof channel.
- **Verification & negative-control contracts (`tests/darkmatter_memoria_cloud.rs`, `tests/common/cloud_managed_scenarios.rs`, `tests/cloud_cli_boundary.rs`, `tests/cloud_dpop_e2e_1878.rs`)**:
  - `tests/darkmatter_memoria_cloud.rs` verifies `"darkmatter"` and `"cloud"` alias normalization (canonical emitted `"darkmatter"`), zero `.git` / `decapod.db` / `<repo>.decapod` artifacts, fail-closed invalid/credential-bearing URI and unauthenticated checks, and loopback Propodus Migration 137 (`propodus_memoria_write_v1`/`propodus_memoria_read_v1`, `payload_b64`, 2.5 MiB archive 1 MiB batch cap + reassembly, cross-repo isolation, SHA-256 corruption rejection, and 401 fail-closed without secret leakage).
  - `tests/common/cloud_managed_scenarios.rs` routes `/rest/v1/rpc/propodus_memoria_{read,write}_v1` through per-scope `memoria_core::storage_backend::InMemoryBackend` stores (`handle_wire_read`/`handle_wire_write`).

## Embedded `decapod memoria` CLI & Version/Capabilities Contracts (`src/decapod/core/memoria_cli.rs`, `src/decapod/core/rpc.rs`, `src/decapod/cli.rs`)

- **`decapod system version [--format {text,json}]`**:
  - Default `text` mode preserves `Decapod version: <semver>\n` as line 1 and prints `  Embedded Memoria core: <memoria_core_version> (CLI: \`decapod memoria\`)` with zero stderr and zero `.decapod/` mutations.
  - `--format json` emits `{ "version", "memoria_core_version", "memoria_core", "memoria": EmbeddedMemoriaInfo }`.
- **`decapod capabilities --format json` (`CapabilitiesReport`)**:
  - Additively exposes `memoria_core_version: String`, `memoria: Option<EmbeddedMemoriaInfo>`, capability `memoria.embedded`, and subsystem `memoria` (`version`, `discover`, `schema`, `init`, `status`, `remember`, `recall`, `search`, `exec`).
- **`decapod memoria [--store <PATH>] <subcommand>` (`MemoriaCli`, `MemoriaCommand`, `MEMORIA_VERSION_SCHEMA = "decapod.memoria-version.v1"`)**:
  - Exports `EmbeddedMemoriaInfo`, `embedded_memoria_core_version`, `static_embedded_memoria_info`, `probe_standalone_memoria_bin`, `runtime_embedded_memoria_info`, and `build_system_version_json`.
  - Subcommands: `version [--format json|text]`, `discover`, `schema`, `init [--dir <DIR>] [--format json|text]`, `status [--dir <DIR>] [--rev <REV>] [--format json|text]`, `remember --content <TEXT> [--title <TITLE>] [--scope <SCOPE>] [--tags <CSV>] [--provenance <PROV>] [--sensitivity <SENS>] [--dir <DIR>] [--format json|text]`, `recall <QUERY> [--dir <DIR>] [--rev <REV>] [--limit <N>] [--format json|text]`, `search <QUERY> [--dir <DIR>] [--rev <REV>] [--limit <N>] [--format json|text]`, and `exec [--dir <DIR>] -- <ARGS...>`.
  - Fail-closed diagnostics: `MEMORIA_NESTED_GIT_FORBIDDEN`, `MEMORIA_EMPTY_CONTENT`, `MEMORIA_EMPTY_QUERY`, `MEMORIA_INVALID_SENSITIVITY`, `MEMORIA_EXEC_ARGS_REQUIRED`, `MEMORIA_CLI_UNAVAILABLE`, `MEMORIA_CLI_UNTRUSTED_BINARY`, `MEMORIA_CLI_INCOMPATIBLE`, and `MEMORIA_CLI_EXIT_NONZERO`.
  - Verified end-to-end in `tests/memoria_cli_integration.rs` and synchronized in `docs/agent/command-contracts.md` (`src/decapod/core/docs_cli.rs::memoria_command_contract`).

## Cross-Repo Release Cascade v2 Step-2 Live Workflow Contracts (`cicd_01matfabfjfjktah`)

- **Active `.github/workflows/emit-release-cascade.yml` (`sha256:402ef1040204d41933a84e4a0e85dde6bf9a74514b9086685ede3ab49727b14d`)**: Live on `DecapodLabs/decapod`, byte-identical to `tests/fixtures/emit-release-cascade.yml` and admitted by `v0.204.1` `src/decapod/core/readiness_profile.rs`. Triggered by `release: types: [published]` and `workflow_dispatch` (`tag: string`), with zero `pull_request:` triggers; mints independent per-target GitHub App tokens (`pincher`, `darkmatter`, `homebrew-tap`, each `continue-on-error: true`, zero batch HTTP 422 failure propagation) and dispatches `upstream-release-published` (`decapodlabs.release_cascade.v1`) with per-target `$GITHUB_STEP_SUMMARY` status reporting.
- **Active `.github/workflows/cascade-upgrade.yml` (`sha256:4c1d9b62fbc7cebea1b6aaebb9bd27e5edc5d4001049a318e7311db171c8dc38`)**: Live on `DecapodLabs/decapod`, byte-identical to `tests/fixtures/cascade-upgrade.yml` and admitted by `v0.204.1` `src/decapod/core/readiness_profile.rs`. Triggered by `repository_dispatch: types: [upstream-release-published]`, `schedule` (`cron: '23 */2 * * *'`), and `workflow_dispatch` (`dry_run: boolean`), with zero `pull_request:` triggers; installs pinned Bazelisk `v1.26.0`, invokes `assets/tools/cascade-upgrade-deps.py --apply --update-bazel-lock`, gates behind Python unittest, `cargo test --locked --test release_dependency_policy`, and `cargo check --locked --all-features --tests`, installs SHA-256-verified pinned `decapod` to reconcile `.decapod/config.toml` `reviewed_sources_digest`, refresh managed specs, and record `.decapod/governance.json` claim/plan/trajectory/spec-reviews/checkpoint, and commits via GitHub GraphQL `createCommitOnBranch` with `fix(deps): cascade upgrade (${CHANGES_SUMMARY})`.
- **Inventory & byte-parity test gates (`tests/source_ci_profile_policy.rs`, `assets/tools/test_cascade_upgrade_deps.py`)**: Enforces 12-workflow inventory parity, zero `pull_request:` triggers on both live cascade workflows, and byte-for-byte SHA-256 parity between `.github/workflows/{emit-release-cascade,cascade-upgrade}.yml` and `tests/fixtures/{emit-release-cascade,cascade-upgrade}.yml`.

## Cross-Repo Release Cascade v2 Step-1 Admission & `dactyl -

> memoria -> decapod` Upgrader Contracts (`cicd_01marb4dgcjf7754`)

- **Canonical `memoria-core -> dactyl-db` cascade upgrader CLI (`assets/tools/cascade-upgrade-deps.py`, schema `decapod.cascade_upgrade.v2`)**:
  - Makes `DecapodLabs/memoria` (`memoria-core`) the sole canonical upstream driver — never advances `dactyl-db` independently ahead of `memoria-core`.
  - Independently verifies latest stable non-draft, non-prerelease `DecapodLabs/memoria` GitHub Release (`M`) and non-yanked `crates.io` parity for both `memoria-core` and `memoria-ai`, extracts the single normal `dactyl-db` exact `=X.Y.Z` pin (`D`) from `/api/v1/crates/memoria-core/{M}/dependencies`, and independently verifies non-yanked `crates.io` `/api/v1/crates/dactyl-db/{D}` plus non-draft, non-prerelease `DecapodLabs/dactyl` GitHub Release `v{D}`.
  - Exits `3` (`waiting_on_upstream`, zero edits) on any diamond skew, missing/non-exact `dactyl-db` dep, yanked crate, or missing GitHub release; exits `4` (`downgrade_refused`, zero edits) on any downgrade of `memoria-core` or `dactyl-db`; exits `0` (`converged`, zero edits) when already synchronized.
  - Options: `--dry-run` (default) | `--apply`, `--json`, `--cargo-toml <PATH>`, `--cargo-lock <PATH>`, `--policy-test <PATH>`, `--interfaces-spec <PATH>`, `--cargo-bin <BIN>`, `--update-bazel-lock`, `--bazel-bin <BIN>`, `--fixtures-json <PATH>`, `--github-api-base <URL>`, `--crates-api-base <URL>`, `--summary-file <PATH>`. On `--apply`, atomically updates `Cargo.toml`, `Cargo.lock`, `tests/release_dependency_policy.rs`, optional `MODULE.bazel.lock` (`bazelisk`/`bazel mod deps --lockfile_mode=update`), and the bounded `<!-- decapod-upstream-pins:start/end -->` block below with full rollback on any failure.
- **Staged Step-2 v2 cascade workflow fixtures & controller digest admission (`src/decapod/core/readiness_profile.rs`, `tests/fixtures/{emit-release-cascade,cascade-upgrade}.yml`)**:
  - `EMIT_RELEASE_CASCADE_WORKFLOW_DIGEST = "sha256:402ef1040204d41933a84e4a0e85dde6bf9a74514b9086685ede3ab49727b14d"`: Per-target GitHub App token minting (`pincher`, `darkmatter`, `homebrew-tap` individually, each `continue-on-error: true`, zero batch 422 failure propagation, zero `pull_request:` triggers).
  - `CASCADE_UPGRADE_WORKFLOW_DIGEST = "sha256:4c1d9b62fbc7cebea1b6aaebb9bd27e5edc5d4001049a318e7311db171c8dc38"`: Uses `fix(deps): cascade upgrade (${CHANGES_SUMMARY})` so merges cut a `release-plz` release, installs pinned Bazelisk `v1.26.0` + `--update-bazel-lock`, installs SHA-256-verified pinned `decapod` binary (`Cargo.toml` / `.manifest.json` / `AGENTS.md`) to reconcile `.decapod/config.toml` `reviewed_sources_digest`, refresh managed specs (`decapod rpc --op specs.refresh`), and record claim/plan/trajectory/spec-reviews/checkpoint in `.decapod/governance.json`, and commits via GitHub GraphQL `createCommitOnBranch` for GitHub-verified signatures on `cascade/deps-upgrade`.

<!-- decapod-upstream-pins:start -->
### Upstream Cascade Dependency Pins (`dactyl -> memoria -> decapod`)

- **Canonical Upstream Driver:** `DecapodLabs/memoria` (`memoria-core = "=0.6.0"`, verified against `memoria-ai` crates.io parity and `DecapodLabs/memoria` GitHub Releases)
- **Declared Transitive Substrate Pin:** `dactyl-db = "=0.30.3"` (transitive via `memoria-core` with zero direct `Cargo.toml` edge, resolved from `memoria-core` crates.io dependency metadata and independently verified against `crates.io` and `DecapodLabs/dactyl` GitHub Releases)

| Crate | Upstream Repository | Exact Pin | Verified `Cargo.lock` SHA-256 (`crates.io`) |
| --- | --- | --- | --- |
| `memoria-core` | `DecapodLabs/memoria` | `=0.6.0` (direct `Cargo.toml`) | `517dfed2551f7ec91f5b16b289846c37dc37935b90efdcbd5dc4a01ec68114d5` |
| `dactyl-db` | `DecapodLabs/dactyl` | `=0.30.3` (transitive via `memoria-core`) | `44ccfaa08dc711d27828bbbac93e15fe5fb10fdf636209a5be983997c1d9b152` |
<!-- decapod-upstream-pins:end -->

## Canonical `[repo].backend = "local"` (Memoria Sidecar), Legacy SQLite & ETL Cutover Contracts (#2725, #2722)

- **Configuration & CLI selectors (`src/decapod/cli.rs`, `docs/agent/config-schema.md`, `src/decapod/core/docs_cli.rs`, `src/decapod/core/rpc.rs`)**:
  - `[repo].backend = "local"` (default; compatible aliases `"state"`, `"sidecar"`) normalizes to `BackendType::Local`, serializes as `"local"`, and pairs with `[state].backend = "sidecar"` on fresh `decapod init` and post-migration configs (`decapod capabilities --format json` exposes `local` as default alongside `sqlite` and `cloud` plus `backend.local`, `backend.state`, `backend.sqlite`, `backend.cloud`).
  - `[repo].backend = "sqlite"` (`decapod init --backend sqlite`) selects explicit legacy SQLite opt-in (`.decapod/data/decapod.db`) and is the rollback target of `decapod state rollback`.
  - `[repo].backend = "darkmatter"` (alias `"cloud"`) preserves canonical `"darkmatter"` serialization and hosted Dactyl routing unchanged.
- **Runtime resolution & status surface (`src/decapod/core/state_runtime.rs`, `src/decapod/lib.rs::run_state_command`)**:
  - Exports `effective_state_backend_for_project`, `has_legacy_unmigrated_sqlite_db`, `is_sqlite_project`, `is_sqlite_store_root`, and `resolved_backend_status_label`, surfacing `"resolved_backend"` (`"local (memoria sidecar)"` | `"local (legacy sqlite — run decapod state migrate)"` | `"sqlite"` | `"cloud"`) and `"physical_state_backend"` in `decapod state status --format json` and text output alongside sibling `<project>.decapod` path/remote/counts and Plane 4 witness count.
- **Migration, verification & rollback CLI (`src/decapod/core/state_migrate.rs`, `tests/state_backend_e2e.rs`)**:
  - `decapod state migrate --dry-run [--format json]` reports exact table counts, broker read-bloat reclamation, target `<parent>/<project>.decapod` path, and private `<org>/<project>.decapod` remote provisioning commands with zero disk mutations.
  - `decapod state migrate [--format json]` writes verified `.decapod/data/decapod.db.pre-v1-backup`, exports all SQLite tables + `.decapod/memoria/` + Plane 4 `witnesses.db`, verifies parity, persists `.decapod/data/migration_receipt.json`, sets `[repo].backend = "local"` + `[state].backend = "sidecar"`, and retires active `.decapod/data/decapod.db`.
  - `decapod state verify [--format json]` independently re-verifies `<parent>/<project>.decapod` and isolated Plane 4 witnesses against `migration_receipt.json` and frozen backup SHA-256.
  - `decapod state rollback [--format json]` non-destructively restores `[repo].backend = "sqlite"` + `[state].backend = "sqlite"` and byte-identical `.decapod/data/decapod.db` while preserving `<parent>/<project>.decapod`.

## Sidecar prerequisite observations (#2479)

A sidecar work claim reads active task data and dependency readiness from one frontier. A missing active subject returns a lookup error from the readiness helper. An observed task with no dependencies remains ready. A configured remote refresh failure aborts the work claim read. Explicit local-only readers work offline.

## Explicit prerequisite disposition (#2479)

A supplied DependencyReadiness object must carry an explicit state. Missing nested state fails deserialization. The is_ready predicate additionally rejects recorded blockers, cycles, empty task identities, unfinished dependencies and missing or unsuccessful verification. Explicit ready with an observed empty set remains valid. The enclosing adapter still owns evidence coverage.

## Cross-Repo Release Cascade Step-1 Admission & Dependency Auto-Updater Contracts (`data_01maqan6xdej0s4c`)

- **Readiness profile admission (`src/decapod/core/readiness_profile.rs`, `src/decapod/core/init_reconciliation/mod.rs`)**:
  - Exports `pub(crate) const EMIT_RELEASE_CASCADE_WORKFLOW_PATH` (`".github/workflows/emit-release-cascade.yml"`), `pub(crate) const CASCADE_UPGRADE_WORKFLOW_PATH` (`".github/workflows/cascade-upgrade.yml"`), exact reviewed SHA-256 digests (`EMIT_RELEASE_CASCADE_WORKFLOW_DIGEST = "sha256:5a1eaa36d6dc48cabbfe340242af67fda9ba6613bedc81bb2dda07afce5b84ea"`, `CASCADE_UPGRADE_WORKFLOW_DIGEST = "sha256:5683f09bd24e2d29f7940e0614be3041b72f74cc23d8ff7d2b1ddd21796805d3"`), and `SourceInventory::validate_cascade_workflows()`.
  - Verified against pinned fixtures (`tests/fixtures/emit-release-cascade.yml`, `tests/fixtures/cascade-upgrade.yml`) by `core::readiness_profile::tests::reviewed_cascade_workflows_admitted_only_at_exact_digests_without_changing_pr_obligations`.
- **Downstream dependency auto-updater CLI (`assets/tools/cascade-upgrade-deps.py`, schema `decapod.cascade_upgrade.v1`)**:
  - Options: `--dry-run` (default) | `--apply`, `--json`, `--cargo-toml <PATH>`, `--cargo-lock <PATH>`, `--policy-test <PATH>`, `--cargo-bin <BIN>`, `--fixtures-json <PATH>`, `--github-api-base <URL>`, `--crates-api-base <URL>`, `--summary-file <PATH>`.
  - Exit codes: `0` (`converged`, `dry_run_update`, or `updated`), `1` (`error`), `3` (`waiting_on_upstream`), `4` (`downgrade_refused`).
  - Managed crates: `dactyl-db` (`DecapodLabs/dactyl`) and `memoria-core` (`DecapodLabs/memoria`, checking `memoria-ai` crates.io parity).
- **Staged Step-2 cascade workflow contracts (`tests/fixtures/emit-release-cascade.yml`, `tests/fixtures/cascade-upgrade.yml`, activated under `.github/workflows/` in Step 2 after controller release)**:
  - `emit-release-cascade.yml`: `release: types: [published]` + `workflow_dispatch` (`tag: string`); mints `CASCADE_APP_*` -> `GH_APP_*` scoped to `pincher,darkmatter,homebrew-tap` (`continue-on-error: true`); emits `repository_dispatch` (`event_type: "upstream-release-published"`, `decapodlabs.release_cascade.v1`) to `DecapodLabs/{pincher,darkmatter,homebrew-tap}` with non-failing `skipped_unconfigured` fallback.
  - `cascade-upgrade.yml`: `repository_dispatch: types: [upstream-release-published]`, `schedule` (`cron: '23 */2 * * *'`), and `workflow_dispatch` (`dry_run: boolean`); runs `assets/tools/cascade-upgrade-deps.py`, gates behind `python3 -m unittest discover -s assets/tools -p 'test_*.py' -v`, `cargo test --locked --test release_dependency_policy`, and `cargo check --locked --all-features --tests`, and opens/updates PR branch `cascade/deps-upgrade` against `master` (`CASCADE_APP_*` -> `GH_APP_*` -> `github.token`).

## Darkmatter Pro CLI Enrollment, Zero-Setup Onboarding & Diagnostic Contracts

- **Purchase-first enrollment constants & builders (`src/decapod/core/cloud_client.rs`)**:
  - `CLOUD_DARKMATTER_URL` remains `"https://decapodlabs.ai/darkmatter/"` (preserving `cloud_mfa::CLOUD_MFA_SETUP_URL` and `darkmatter_destination_url(repo_slug, Some("mfa"))` -> `https://decapodlabs.ai/darkmatter/?step=mfa[&repo=...]`).
  - `CLOUD_PRICING_URL` and `CLOUD_SIGNUP_URL` resolve to `"https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=cli"`.
  - `pricing_enrollment_url(repo_slug)` and `signup_enrollment_url(repo_slug)` append `&repo=<rfc3986(slug)>` only when `is_valid_repo_slug(slug)` succeeds and fall back to `CLOUD_PRICING_URL` otherwise, with zero hardcoded USD price tables and zero `/pricing`, `/signup`, `/admin`, or `/auth/github` paths.
  - `encode_rfc3986` is `pub(crate)` for consistent percent-encoding across cloud handoff builders.
- **Zero-setup contributor sign-in handoff (`src/decapod/core/cloud_zero_setup_onboarding.rs`)**:
  - `evaluate_zero_setup_onboarding` emits `minimal_signin_url = https://decapodlabs.ai/darkmatter/?intent=onboard&purchase_contract=darkmatter_pro&source=cli&repo=<rfc3986(slug)>&op=<rfc3986(operation_id)>` for both `UnauthenticatedFreshClone` / `ExpiredOrRevoked` and expired `TrustedSessionReusable` custody states, preserving exact `operation_id` and `original_prompt_digest` resumption parity without emitting dead `/auth/github` routes.
- **User-facing CLI diagnostics & customer billing boundary (`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_project.rs`, `src/decapod/lib.rs`, `docs/cloud-repository-billing.md`)**:
  - `diagnostic_for_status_code`, `transport_error_ref_for_operation`, `admin_transport_error_with_metadata`, `status_live`, and `cloud_project::require_or_reconcile` direct users to `"Darkmatter Settings"` / `"Darkmatter Pro"` instead of `"Darkmatter Admin"`, while `cloud_project::enrich_diagnostic` suppresses purchase/settings CTAs (`Darkmatter Settings ->`, `Darkmatter Admin ->`, `enrollment_url`) whenever `admin_contact_required == Some(true)`.
  - `docs/cloud-repository-billing.md` describes server-side grants and expiration/revocation rechecks using `"the Darkmatter Pro cloud control plane"` while preserving `docs/docs.json` chapter parity (`tests/docs_manifest_parity.rs`).

## CLI Version Surface & Local Container Candidate Recovery Contracts (#2702, #2706)

- **Top-level version invocations (`decapod --version`, `decapod -V`, `decapod version`)**: Read-only, zero-side-effect invocations that print `env!("CARGO_PKG_VERSION")` and exit `0` outside any Git/Decapod checkout without touching `.decapod/` or requiring `decapod docs ingest` / `decapod session acquire`.
- **Local container candidate custody contract (`src/decapod/core/todo.rs` re-exporting `CONTAINER_CANDIDATE_CUSTODY_FILENAME`, `ContainerCandidateCustody`, `verify_host_live_claim_for_candidate`)**: `decapod auto container run --headless --local-only --agent <actor> --task-id <task> --branch <branch> --candidate <full-oid> --cmd '...'` may be invoked directly from the retained claimed worktree without `--repo` (documented in `docs/agent/payload-examples.md` and `src/decapod/core/workspace.rs::container_custody_snapshot_blocker`). Nonzero exit codes from `user_cmd`—including failed non-final AND-list elements—always abort before checkpointing and never report `status: "ok"`.
- **Quickstart install ordering (`docs/book/src/quickstart.md`)**: Lists `brew install decapodlabs/tap/decapod` cleanly ahead of `cargo binstall decapod` and `cargo install decapod --locked`.

## Direct Local-Operator Database CLI & Same-Parent Governed `db.recover` Contracts (#2720)

- **Public `db_maintenance` helpers (`src/decapod/core/db_maintenance.rs`)**:
  - Exports `check_direct_local_operator_context(&Path) -> Option<CanonicalMaintenancePolicy>`, `record_direct_local_operator_audit(&CanonicalMaintenancePolicy, &str, &str, &str, Option<String>)`, and `validate_agent_recovery_archive_destination(&CanonicalMaintenancePolicy, &Path) -> Result<PathBuf, (&'static str, String)>`.
  - Emits typed refusal code `RECOVERY_ARCHIVE_OUTSIDE_DATA_DIR` whenever governed `db.recover` receives an archive path outside canonical `.decapod/data/`.
- **CLI & Agent Documentation Contracts (`src/decapod/lib.rs`, `docs/agent/command-contracts.md`, `docs/agent/error-recovery.md`, `tests/sqlite_maintenance.rs`)**:
  - Top-level `decapod data db {verify,backup,recover}` executes direct local-operator maintenance only on the canonical protected `local`-backend checkout with `DECAPOD_AGENT_ID` unset and no governed flags; `--governed`, `DECAPOD_AGENT_ID`, worktree paths, unmerged branches, `data db maintain ...`, RPC `data.database.*`, and `backend = "darkmatter"` / `"state"` continue enforcing governed admission.
  - Verified by `db_maintenance::tests::recovery_archive_destination_is_confined_to_canonical_data_dir`, `tests/sqlite_maintenance.rs::local_operator_database_cli_recovers_corrupt_git_repo_and_keeps_agent_worktree_cloud_fail_closed`, and `tests/sqlite_maintenance.rs::governed_db_recover_validates_same_parent_data_dir_and_recovers_end_to_end`.

## Public Onboarding Surface (`#2710`), Embedded Product Field Guide & `decapod onboarding` CLI

- **One-command human onboarding surface (`README.md`, `docs/book/src/{index,quickstart,introduction,concepts/faq,configuration,reference/nix}.md`, `docs/docs.json`)**: Presents `brew install DecapodLabs/tap/decapod` followed by pasting `use decapod in this repo` into the user's coding agent and linking `https://decapodlabs.ai/docs/decapod/`, removing manual human `decapod init`, setup wizard, and cloud login steps from human onboarding while retaining Cargo (`cargo binstall decapod`, `cargo install decapod --locked`) and Nix (`nix profile install github:DecapodLabs/decapod`) secondary options and full technical CLI reference pages (`docs/book/src/reference/{cli,propodus,cloud-projects}.md`).
- **Read-only CLI contract (`decapod onboarding [--dir <PATH>] [--format text|json]`, schema `decapod.onboarding.v1`)**:
  - Exported from `src/decapod/core/onboarding.rs` (`ONBOARDING_SCHEMA_VERSION`, `PRODUCT_FIELD_GUIDE_DOC_ID`, `OnboardingState`, `ExistingInstructionFile`, `ProductFieldGuideRef`, `OnboardingStep`, `OnboardingReport`, `inspect_onboarding`, `format_onboarding_text`).
  - Discoverable from `decapod --help`, `decapod capabilities --format json` (`onboarding.inspect` in `src/decapod/core/rpc.rs::static_capabilities`), and generated `docs/agent/command-contracts.md` (`src/decapod/core/docs_cli.rs::build_docs`).
  - Emits only verified real commands (`decapod docs show product-field-guide --source embedded`, `decapod init with --dry-run --backend local`, `decapod init with --backend local`, `decapod docs ingest`, `decapod session acquire`, `decapod rpc --op agent.init`, `decapod workspace status`) and omits `decapod init` whenever `state == "initialized_resume"`.
- **Embedded Product Field Guide (`docs/agent/product-field-guide.md`, schema `decapod.product-field-guide.v1`)**:
  - Accessible offline via `decapod docs list`, `decapod docs show product-field-guide --source embedded`, `decapod docs ingest`, and `decapod docs search`, indexed in `docs/agent/{README.md,api-index.md,llms.txt}`, and strictly excluded from `decapod constitution list`.

## Regression Scenario Fixture, Execution Mode & Advisory Grader Eval Interfaces (`src/decapod/plugins/eval.rs`, #2696)

- **Proposal-only fixture contract (`decapod.eval-regression-fixture-proposal.v1`, `decapod qa eval propose-fixture --input-file <PATH>`)**:
  - Exports `RegressionScenarioFixtureInput`, `RegressionScenarioFixtureProposal`, `MockExternalToolSpec`, `DeterministicCheckSpec`, `ScenarioCaseSpec`, `TestWeaknessFinding`, `propose_regression_scenario_fixture`, `inspect_fixture_test_weakness`, `verify_scenario_fixture_proposal`, and `proposal_to_required_eval_cases`.
  - Fail-closed error codes: `EVAL_FIXTURE_RAW_TRANSCRIPT_FORBIDDEN`, `EVAL_FIXTURE_HIDDEN_REASONING_FORBIDDEN`, `EVAL_FIXTURE_SECRET_FORBIDDEN`, `EVAL_FIXTURE_PRIVATE_SOURCE_FORBIDDEN`, `EVAL_FIXTURE_SIZE_EXCEEDED`, `EVAL_HOLDOUT_NOT_FROZEN`, `EVAL_FIXTURE_TAMPERED`, `EVAL_FIXTURE_PROPOSAL_ONLY_VIOLATION`, and `EVAL_FIXTURE_WEAKNESS_BLOCKED`.
- **Additive `qa eval plan`, `ingest-run`, `judge`, and `aggregate` flags & schemas**:
  - `qa eval plan` adds optional `--execution-mode`, `--subject-repo`, `--baseline-revision`, `--candidate-revision`, `--baseline-subject-digest`, `--candidate-subject-digest`, `--policy-hash`, `--compiler-hash`, `--test-suite-hash`, and repeatable `--replay-fidelity-limit`; `--required-case` adds optional `partition=regression|adversarial|holdout`, `holdout_frozen_digest`, `policy_hash`, `compiler_hash`, `test_suite_hash`, and `require_failing_baseline`.
  - `qa eval ingest-run` adds optional `--execution-mode`, `--external-state-mode`, `--subject-repo`, `--subject-revision`, `--subject-digest`, `--policy-hash`, `--compiler-hash`, `--test-suite-hash`, and `--holdout-frozen-digest`, rejecting invalid offline determinism claims (`EVAL_DETERMINISM_CLAIM_INVALID`), execution-mode mismatches (`EVAL_EXECUTION_MODE_MISMATCH`), and subject mismatches (`EVAL_SUBJECT_BINDING_MISMATCH`).
  - `qa eval judge` adds optional `--advisory-only`, `--judge-model-id`, `--judge-prompt-hash`, and `--judge-rubric-version`, supporting explicit `pass|fail|unknown` verdicts via `record_advisory_judgment` and `summarize_advisory_sensitivity` while rejecting non-advisory `unknown` submissions (`EVAL_JUDGE_UNKNOWN_NOT_PROOF`).
- **Exact-subject regression proof verification (`decapod.eval-regression-proof.v1`)**:
  - Exports `CurrentRegressionSubject`, `RegressionProofVerdict`, and `verify_regression_fixture_proof`, surfacing fail-closed invalidation codes (`EVAL_PROOF_INVALIDATED_INPUT_CHANGED`, `EVAL_PROOF_INVALIDATED_TEST_CHANGED`, `EVAL_PROOF_INVALIDATED_POLICY_CHANGED`, `EVAL_PROOF_INVALIDATED_COMPILER_CHANGED`, `EVAL_PROOF_INVALIDATED_REPO_CHANGED`, `EVAL_PROOF_INVALIDATED_REVISION_CHANGED`, `EVAL_PROOF_INVALIDATED_SUBJECT_CHANGED`, `EVAL_PROOF_INVALIDATED_IDENTICAL_SUBJECT`, `EVAL_HOLDOUT_ISOLATION_VIOLATION`, `EVAL_REGRESSION_BASELINE_DID_NOT_FAIL`, `EVAL_OFFLINE_REPLAY_REQUIRED`) and a compact `typed_evidence_digest`.
- **Failure-family investigation index contract (`decapod.eval-failure-family-index.v1`, `FAILURE_FAMILY_INDEX` artifact)**:
  - Exports `FAILURE_FAMILY_INDEX_SCHEMA`, `FAILURE_SIGNATURE_NORMALIZER_V1`, `FAILURE_SIGNATURE_NORMALIZER_V2`, `RedactedFailureObservation`, `FailureApplicableSubject`, `FailureApplicableSubjectKey`, `FailureObservationSourceKind` (`eval_run | verification_check | incident_bundle | portable_observation | memoria_recall`), `FailureCoverageStatus`, `OccurrenceIdentityStatus`, `FailureOccurrenceDisposition`, `FamilyObligationStatus`, `FailureClassificationCorrection`, `QualifiedRepairRecord`, `RelatedCallObservation`, `FailureFamilyGroupingInput`, `NormalizedFailureSignature`, `ClassificationRevisionEntry`, `FailureIdentityConflict`, `PreservedFailureOccurrence`, `FailureFamily`, `FailureFamilyIndex`, `FailureObservationContext`, `normalize_failure_signature`, `group_failure_families`, `verify_failure_family_index`, `failure_observation_from_eval_run`, `failure_observation_from_portable_observation`, and `failure_observation_from_incident_bundle`.
  - Fail-closed error codes: `EVAL_FAILURE_SIGNATURE_VERSION_UNSUPPORTED`, `EVAL_FAILURE_OBSERVATIONS_EXCEEDED`, `EVAL_FAILURE_OBSERVATION_INVALID`, `EVAL_FAILURE_CORRECTION_INVALID`, `EVAL_FAILURE_FAMILY_SCHEMA_MISMATCH`, `EVAL_FAILURE_FAMILY_AUTHORITY_VIOLATION`, `EVAL_FAILURE_FAMILY_TAMPERED`, plus all fixture redaction codes (`EVAL_FIXTURE_{RAW_TRANSCRIPT,HIDDEN_REASONING,SECRET,PRIVATE_SOURCE}_FORBIDDEN`).

## Detached Cryptographic Admission Receipt & Offline Verification Contracts

- **Core admission receipt contract (`src/decapod/core/admission_receipt.rs`)**:
  - Constants: `ADMISSION_RECEIPT_SCHEMA` (`"decapod.admission-receipt.v1"`), `ADMISSION_RECEIPT_ENVELOPE_SCHEMA` (`"decapod.admission-receipt-envelope.v1"`), `ADMISSION_RECEIPT_DOMAIN_SEPARATOR` (`"decapod.admission-receipt.v1\n"`), `ADMISSION_RECEIPT_PATH_ENV` (`"DECAPOD_ADMISSION_RECEIPT_PATH"`), `DEFAULT_ADMISSION_CLOCK_SKEW_SECS` (`300`).
  - Types: `AdmissionReceiptPayload` (`canonical_payload_bytes`, `payload_sha256`, `signing_input`), `AdmissionReceiptEnvelope`, `PinnedTrustRoot`, `ExpectedAdmissionCandidate`, `VerifiedAdmissionReceipt`, and `AdmissionVerificationError`.
  - Functions: `verify_admission_receipt`, `compute_release_fingerprints_digest`, `compute_manifest_digest`, `compute_policy_digest`, `compute_checkpoints_digest`, `detached_receipt_path`, `write_detached_receipt`, `read_detached_receipt`, `read_pinned_trust_root`, `wrap_ed25519_spki_der`, `wrap_p256_spki_der`, `admission_crypto_agility_descriptor`.
- **Runtime public identity & specs manifest extensions (`src/decapod/core/enterprise_auth.rs`, `src/decapod/core/project_specs.rs`)**:
  - `EffectiveConfigV1.assurance: Option<EffectiveAssuranceConfig>` (`mode`, `protection_state`, `scope_id`, `key_id`, `key_epoch`, `sig_alg`, `public_key_encoding`, `public_key_b64`, `public_key_fingerprint`, `policy_digest`, `revocation_epoch`; omitted when `None`).
  - `ProjectSpecsManifest.{assurance_key_id, assurance_key_epoch, assurance_public_key_fingerprint}` (all `Option`, omitted in local/state modes, `schema_version` unchanged at `"1.1.0"`).
- **Hosted control transport & validation enforcement (`src/decapod/core/cloud_proof.rs`, `src/decapod/core/validation_runtime.rs`)**:
  - Exposes `ADMISSION_RECEIPT_ISSUE_OP`, `ADMISSION_RECEIPT_GET_OP`, `AdmissionReceiptIssueRequest`, `AdmissionReceiptGetRequest`, `AdmissionReceiptResponse`, `issue_admission_receipt`, `get_admission_receipt`, `DactylProofControlTransport::{issue_admission_receipt, get_admission_receipt}`, and `validation_runtime::verify_darkmatter_admission_for_candidate` with fail-closed `ADMISSION_*` blocker codes (`ADMISSION_KEY_REVOKED`, `ADMISSION_KEY_SUSPENDED`, `ADMISSION_RECEIPT_MISSING`, `ADMISSION_STALE_KEY_EPOCH`, `ADMISSION_SIGNATURE_INVALID`, `ADMISSION_PUBLIC_KEY_FINGERPRINT_MISMATCH`, `ADMISSION_RELEASE_FINGERPRINTS_MISMATCH`, etc.).
- **Offline CLI & forge-agnostic remote identity (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/repo_identity.rs`, `src/decapod/core/docs_cli.rs`)**:
  - CLI: `decapod verify-admission --receipt <PATH> --trust-root <PATH> --candidate-commit <SHA> --candidate-tree <SHA> --accepted-base-commit <SHA> --accepted-base-tree <SHA> --target-ref <REF> --policy-digest <SHA256> --manifest-digest <SHA256> --release-fingerprints-digest <SHA256> --checkpoints-digest <SHA256> [--project-id <ID>] [--tenant-id <ID>] [--now-epoch <SECS>] [--max-clock-skew-secs <SECS>] [--format json|text]`.
  - Remote identity: `parse_forge_agnostic_remote` and `RepositoryIdentity::remote_identity_digest` / `compute_remote_identity_digest` provide deterministic protocol-independent SHA-256 identity digests across GitHub, GitLab, Forgejo, Gitea, and self-hosted Git origins.

## Verification Qualification Schemas, Conformance Receipts & Editorial/Brand Contracts (#2703, #2704)

- **Frozen contract inventory (`tests/verification_qualification_2703/contracts.v1.json`, schema `decapod.verification-qualification-contracts.v1`)**:
  - Declares risk-ranked verification contracts split across `train_calibration` (7 cases) and `frozen_holdout` (8 cases) with fixed seed `27032026`, 7-state taxonomy (`killed | survived | invalid | equivalent | timeout | not_run | indeterminate`), exact source files, symbols, mutation snippets, independent expected verdicts, and authoritative `cargo test --locked --offline` commands.
- **Machine-readable empirical assurance & replay receipts (`docs/conformance/empirical-assurance-2704.v1.json`, `docs/conformance/empirical-assurance-2704-replay.json`, `docs/conformance/empirical-assurance-report-2704.md`)**:
  - Schemas `decapod.empirical-assurance-report.v1` and `decapod.empirical-assurance-holdout-replay.v1` bind `commit_sha`, `candidate_binary_sha256`, `contracts_sha256`, Rust/Cargo versions, host OS/arch, pre/post clean baseline results, per-case repeat consistency and evidence SHA-256 digests, explicit denominator `detected / executed_valid_determinate_non_equivalent`, independent holdout agreement (`8/8`), and 5-workflow-class comparative metrics (`5/5` governed vs `0/5` unguarded).
- **Constitution retrieval & public documentation alignment (`assets/constitution.json`, `tests/constitution_doctrine_2400.rs`, `tests/doc_alignment.rs`)**:
  - `decapod constitution get` on `methodology/PRODUCT`, `docs/README`, and `core/DOCS` plus `decapod constitution search --query "editorial doctrine brand invariant wordmark"` surface the capability-first editorial doctrine and canonical Decapod Labs brand asset contract without altering `binding`, `authority`, `authority_review`, or node count (`241`).
  - `tests/doc_alignment.rs` enforces canonical light/dark wordmarks (`logo-a.png` / `logo-b.png`, forbidding `logo-c.png`), Homebrew-first `README.md` install (`brew install decapodlabs/tap/decapod`), `https://decapodlabs.ai/`, `docs/conformance/empirical-assurance-report-2704.md`, and removal of stale `v0.162.0` badge references.

## Headless Onboarding, Sponsorship & Docs Manifest Contracts (#2700, #2672)

- **Headless `decapod init` contract (`src/decapod/onboarding.rs::interactive`)**: `interactive(base_init, proof)` returns `false` whenever `crate::core::headless::is_headless()` is `true`, ensuring `decapod init --headless` and `DECAPOD_HEADLESS=1` never block waiting for interactive terminal input.
- **Docs manifest & book navigation contract (`docs/docs.json`, `docs/book/src/SUMMARY.md`)**: Both manifests include `reference/extensions.md` (`slug: "reference/extensions"`) and `reference/nix.md` (`slug: "reference/nix"`) in exact 1:1 correspondence with `docs/book/src/**/*.md`.
- **Sponsorship & install surfaces (`.github/FUNDING.yml`, `README.md`, `CONTRIBUTING.md`, `docs/book/src/index.md`, `docs/book/src/contributing.md`, `docs/book/src/quickstart.md`)**: Declares `github: [DecapodLabs, alexhraber]` and `ko_fi: decapodlabs` in `.github/FUNDING.yml`, exposes `https://github.com/sponsors/DecapodLabs` links, updates canonical docs URLs to `https://decapodlabs.ai/docs/decapod/`, and documents `brew install decapodlabs/tap/decapod` alongside Cargo installation.

## Multi-Channel Convergence CLI & Consumer CI Workflow Contract (#2675)

- **`assets/tools/verify_release_convergence.py --version <X.Y.Z> [--repo-root <dir>] [--check-local] [--fixture-json <file>]`:** Emits `decapod.release-convergence.v1` JSON reporting per-channel status (`crates_io`, `github_releases`, `cargo_binstall`, `homebrew`, `nix_cachix`, `ghcr`, optional `local`), `native_only_partial`, and typed findings (`DISTRIBUTION_VERSION_DIVERGENCE`, `UNPUBLISHED_REGISTRY_DEPENDENCY`, `HOMEBREW_CHECKSUM_MISMATCH`, `GHCR_ARCH_INCOMPLETE`, `NIX_CACHIX_UNQUALIFIED`, `STALE_SHADOWED_BINARY`, `INCOMPATIBLE_CONTROLLER_CONTRACT`, `PARTIAL_RELEASE_NOT_CONVERGED`). Exits `0` only on full convergence.
- **Consumer `.github/workflows/decapod-validate.yml` (`src/decapod/core/assets.rs::template_github_action`):** Resolves exact `decapod-release` semver from `AGENTS.md`, installs from exact GitHub Release `v${DECAPOD_VERSION}` with mandatory `sha256sum --check --status`, caches strictly under `${{ runner.os }}-decapod-release-v2-${version}`, and verifies `decapod system version` equals `${DECAPOD_VERSION}` before executing `decapod validate`.

## `[repo] backend = "state"` Hardened Policy, Knowledge, Orientation & Migration Contracts (#2647, #2648, #2649, #2650, #2652, #2660)

- **Linearizable Plane 3 `PolicyGrantStore` & receipt interfaces (`src/decapod/core/state_backend.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/plugins/policy.rs`)**:
  - Exports `PolicyTransitionReceiptState` and extends `PolicyGrantStore` with `revoke_approval(&self, approval_id: &str) -> Result<bool, DecapodError>`, `consume_transition_receipt_cas(&self, receipt: &PolicyTransitionReceiptState, approval: Option<&PolicyApprovalRecord>) -> Result<(), DecapodError>`, and `list_consumed_transition_receipts(&self, transition_id: &str) -> Result<Vec<PolicyTransitionReceiptState>, DecapodError>`.
  - Fail-closed receipt/revocation codes: `POLICY_RECEIPT_DIGEST_EMPTY`, `POLICY_RECEIPT_ALREADY_CONSUMED` (single-use atomic CAS replay denial), and `POLICY_APPROVAL_RECEIPT_REVOKED` (post-revocation replay denial).
  - Exports `policy::{live_scoped_approval_ids_state, consumed_transition_receipts_state}` consumed by `repository_profile.rs` and `effective_grant.rs` without touching `decapod.db`.
- **Sidecar migration & obligation interfaces (`src/decapod/core/sidecar_state.rs`, `src/decapod/core/obligation.rs`)**:
  - Exports `SidecarStateRepo::{seed_migrated_completed_ids, seed_migrated_lease_ref}` for idempotent active-lease and completed-DAG seeding during `decapod state migrate`.
  - Under `[repo] backend = "state"`, read/init obligation entrypoints (`initialize_obligation_db`, `list_obligations`, `read_selected_requirement_mappings`, `derive_completion_attempts`, `validate_obligation_graph`) return empty/valid results without opening `decapod.db`, while SQLite-only obligation mutations (`add_obligation`, `complete_obligation`) fail closed with `STATE_OBLIGATION_SQLITE_UNSUPPORTED`.
- **Ambient orientation & lesson recall (`src/decapod/plugins/ambient_learning.rs`, `src/decapod/plugins/knowledge.rs`)**:
  - `ambient_learning::resolve_ambient_knowledge` emits `backend: "state_sidecar"` and `status: "advisory_knowledge_selected" | "no_relevant_advisory_knowledge" | "abstained_tiny_budget" | "unresolved_conflict"` with `treatment: "untrusted_data_not_authority"` and `non_authoritative_data: true`.
  - `knowledge::resolve_applicable_lessons`, `knowledge::decay_knowledge`, `knowledge::log_retrieval_feedback_with_item_ratings`, `knowledge::record_temporal_metadata`, and `knowledge::revoke_knowledge_decision` operate directly against `<repo>.decapod` (returning `file: "sidecar:refs/decapod/governance/knowledge"` on retrieval feedback) with zero `decapod.db` access.

## Container-Validation Dirty Classification, Timeout Floor, Container Custody & Verify Normalization Contracts (#2677, #2678, #2679, #2686)

- **Ephemeral container store snapshot classification (`src/decapod/core/dirty_classification.rs::classify_path`, `#2677`)**:
  - Classifies `.decapod/backups/container-store.<suffix>` paths as `DirtyFileClass::RuntimeEphemeral` (state `"ignored"` in `DirtyClassification`, non-blocking in `validate_commit_often_gate`) while keeping `.decapod/backups/<other>` and empty-suffix `.decapod/backups/container-store./...` as `DirtyFileClass::Unknown`.
- **Outer validation timeout contract (`src/decapod/lib.rs::validate_timeout_secs_for_workspace`, `derive_validate_timeout_secs_from_config`, `#2678`)**:
  - `DECAPOD_VALIDATE_TIMEOUT_SECS` / `DECAPOD_VALIDATE_TIMEOUT_SECONDS` (when positive) overrides all config derivation; otherwise `validate_timeout_secs_for_workspace` returns `120` when no `[proof.repository_contract.executions.*]` budgets are configured, or `(sum(timeout_seconds) + 120).clamp(120, 3600)` when configured.
- **Container launch seed & cross-VM authoring binding contract (`src/decapod/core/workspace.rs::container_workspace_launch_command`, `is_in_container_runtime`; `src/decapod/core/authoring.rs::worktree_git_dir_suffix`, `query_container_rebound_binding`, `#2679`)**:
  - `container_workspace_launch_command` initializes `{store_root}/workspace-leases` (`0700`) before copying `/tmp/decapod-store.db` into `{store_root}/decapod.db`.
  - Inside a container runtime (`DECAPOD_CONTAINER=1`, `/.dockerenv`, `/run/.containerenv`, or `CONTAINER_ID`), `check_authoring` accepts a unique host-recorded `authoring_bindings` row matching `(repository_id, branch, git_dir_path)` alongside active `(task_id, agent_id, lease_generation)` custody without requiring manual `decapod workspace attach`.
- **Validate output hash normalization (`src/decapod/plugins/verify.rs::normalize_validate_output`, `#2686`)**:
  - Strips ANSI codes and `elapsed=\S+`, replaces `decapod_validate_user_`/`decapod_validate_repo_` paths, and normalizes `ve_[0-9a-fA-F]+`, `decapod-readiness-*` directories, `remaining task claim lease (\d+s)`, `duration_ms`/`elapsed_ms`, and `\b\d{10}Z\b` timestamps while preserving all gate/check status lines.

## Release-to-Docs Step-1 Admission & Docs Manifest Contract (`src/decapod/core/readiness_profile.rs`, `docs/docs.json`)

- **Admitted next-hop digest (`readiness_profile::DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST`)**: Exposes `sha256:a07fb206e0addf823069f4b7c4cf339962e1ef635cb0bb4c0bd08dfc6de1fe3b` in `reviewed_next_hop_workflow_digests()` and `validate_release_workflow_pair()` paired with `RELEASE_IMAGES_WORKFLOW_DIGEST` / `NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST`, bound by `tests/fixtures/release_announce_docs_dispatch.patch` and verified by `docs_dispatch_release_workflow_next_hop_digest_matches_reviewed_patch`. Step-2 activation of `.github/workflows/release.yml` remains pending `v0.201.0`.
- **Docs manifest (`docs/docs.json`)**: Updates `"badge"` to `"v0.200.0"` aligned 1:1 with `docs/book/src/SUMMARY.md`.

## Live `[repo] backend = "state"` Runtime, Capability & CLI/RPC Interfaces (#2647, #2649, #2650, #2652, #2660)

- **Capability advertisement (`src/decapod/core/rpc.rs::static_capabilities`)**: Exposes backend `"state"` (`Decapod State Sidecar`, `account_required = false`) and capability `"backend.state"` alongside `"backend.local"` and `"backend.cloud"`.
- **State runtime & Plane 4 custody contracts (`src/decapod/core/state_runtime.rs`, `src/decapod/core/broker.rs`, `src/decapod/core/witness_store.rs`)**:
  - Exports `DbBroker::{effective_backend, is_state}`, `state_runtime::{effective_backend_for_project, project_root_from_store_root, is_state_project, is_state_store_root, resolve_state_config_for_project, resolve_target_for_project, open_sidecar_for_project, open_sidecar_for_store, open_witness_store_for_store}`, `WitnessKind::AuthoringBinding`, and `HostWitnessStore::{open_for_store, delete}`.
- **Extended `SidecarStateRepo` & `state_backend` API (`src/decapod/core/state_backend.rs`, `src/decapod/core/sidecar_state.rs`)**:
  - Adds `TaskCommentRecord`, `PresenceRecord`, `AdvisoryKnowledgeMetadata`, and `REF_PRESENCE_PREFIX` (`"refs/decapod/presence"`).
  - Adds `SidecarStateRepo::{read_manifest, load_frontier_state, list_active_leases, list_provisional_leases, list_resource_locks, record_presence, list_presence, capture_advisory_with_metadata, list_advisory_entries, get_advisory_entry, edit_task, archive_task, comment_task, list_task_comments, renew_lease, yield_lease, release_task_by_actor, handoff_task, complete_task_for_cli, list_completed_tasks, get_completed_task}`.
- **CLI/RPC & container contracts (`src/decapod/core/todo_state.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/db_maintenance.rs`)**:
  - `todo list --status open` on `state` returns all active frontier tasks (`open` and `in_progress`); `--status in_progress` returns leased tasks; `--status done|completed` returns Glacier `ControlPlane` completion receipts; `--status all` returns both active and completed tasks.
  - SQLite-only `todo rebuild`, `todo journal`, and `todo transfer` fail closed with `STATE_SQLITE_COMMAND_UNSUPPORTED`; SQLite `db_maintenance` capabilities fail closed with `STATE_LOCAL_SQLITE_UNSUPPORTED`.
  - `workspace::container_workspace_launch_command` is public and in `state` mode emits `-v '<state_repo>:<state_repo>'` with zero `decapod data database backup` or `decapod.db` bind mount.

## Local container validation without database backup (#2592, #2641)

The optional --candidate argument to decapod auto container run requires --local-only, --branch and --task-id. Supply the full object ID. A denied snapshot reports pending JSON and a failing exit with the retained branch. Initialization surfaces the same blocker for local container workspaces.

## Container custody policy contradiction diagnostics (#2671)

`WorkspaceStatus` (`src/decapod/core/workspace.rs`) and `ReconciliationReport` (`src/decapod/core/init_reconciliation/mod.rs`) expose an optional observational `container_snapshot_blocker: Option<Blocker>` field (omitted when `None` or inside a container) populated whenever local-backend container custody lacks canonical `db.backup` authority. `decapod init --dry-run` prints the blocker via `print_init_reconciliation`, `decapod workspace status` returns it under `workspace.container_snapshot_blocker`, and host `decapod validate` emits `CONTAINER_CUSTODY_POLICY_CONTRADICTION (container_workspace_required)` with the exact `WORKSPACE_CONTAINER_SNAPSHOT_DENIED` code (`POLICY_OPT_IN_DISABLED` or `CAPABILITY_NOT_ALLOWLISTED`) and narrow backup-only maintainer remediation (`[governance.db_maintenance] enabled = true`, `allowed = ["db.backup"]`).

## Decapod `v0.x` `[repo] backend = "state"` (`<repo>.decapod`), Embedded `changelog_reader`, WitnessStore & Broker Contracts (#2647, #2648, #2649, #2650, #2652, #2660)

- **Zero-write read-only & schema-init broker telemetry (`src/decapod/core/broker.rs`, `#2648`)**:
  - Exports `AUDIT_READ_EVENTS_ENV` (`"DECAPOD_AUDIT_READ_EVENTS"`), `ReadAuditEntry`, `ReadAuditTelemetrySnapshot`, `read_audit_telemetry()`, and `DbBroker::with_read_audit(bool)`. Default `DbBroker::new` writes `0` SQLite rows on read-only operations and idempotent `*.init` schema-ensure DDL calls while recording lock-free telemetry; explicit opt-in preserves lock-ordered SQLite auditing.
- **Plane 4 host-local witness contract (`src/decapod/core/witness_store.rs`, `#2648`)**:
  - Exports `WITNESS_DB_NAME` (`"witnesses.db"`), `WitnessKind` (all 8 security-critical action custody classes), `WitnessRecord`, `WitnessMigrationReport`, `WitnessStore`, and `HostWitnessStore::{open, open_isolated, migrate_from_legacy_db}` (keyset-paginated over `WITHOUT ROWID` `request_dedupe`).
- **First-class `[repo] backend = "state"` selector & optional `[state]` topology (`src/decapod/cli.rs`, `src/decapod/core/backend.rs`, `src/decapod/core/state_backend.rs`, `#2652`, `#2660`)**:
  - Extends `BackendType` with `State` (`[repo] backend = "state"`, alias `"sidecar"`, `decapod init --backend state`) alongside `Local` (default) and `Cloud` (`"darkmatter"` / `"cloud"`), adding `BackendRoute::State { state_repo_path, witnesses_db_path }` and `StorageContext::is_state()` while failing closed on cloud URIs/bearers or Dactyl relational dispatch (`src/decapod/core/dactyl.rs`).
  - Additively extends `DecapodProjectConfig` with optional `[state]` (`StateRepoConfig`, omitted by default so `0.x` configs remain byte-compatible) validated in `DecapodProjectConfig::parse` (`INVALID_CONFIG_SCHEMA` on unsafe suffix, `private_only = false`, or blank paths; `STATE_REPO_NESTED_IN_PROJECT` when nested inside the project repo).
  - Exports `StateBackendKind::{from_repo_backend, to_repo_backend}` (`sidecar | sqlite | cloud`), `RemoteProvisioningMode` (`manual | agent_authorized`), `ResolvedStateRepoTarget::{terraform_ops_explanation, manual_remote_provisioning_steps}`, `derive_state_remote_url`, `extract_github_slug`, `AuthorityPlane`, `LeaseAuthority`, `FrontierTask`, `LeaseReceipt`, `TaskCompletionReceipt`, `PolicyApprovalRecord`, `AdvisoryKnowledgeInput`, `AdvisoryKnowledgeHit`, `GovernanceAuditRecord`, and traits `FrontierTodoStore`, `KnowledgePlaneStore`, `AuditDatasetLog`, and `PolicyGrantStore`.
- **`<repo>.decapod` sidecar engine (`src/decapod/core/sidecar_state.rs`, schema `decapod.sidecar-state.v1`, `#2647`, `#2649`)**:
  - Exports `SidecarStateRepo::{init_or_open, init_from_target, open, clone_partial_from_remote, attach_remote_url, push_bootstrap_refs, fetch_control_refs, fetch_writer_refs, push_writer_ref, add_tasks_batch, status, capture_advisory_and_sync, capture_external_memoria_note, enforce_control_plane_record, validate_control_proof_record, seed_sealed_glacier_archives, reconcile_provisional_leases}` implementing `FrontierTodoStore`, `KnowledgePlaneStore`, `AuditDatasetLog`, and `PolicyGrantStore`.
  - Fail-closed diagnostics: `AUTHORITY_WALL_VIOLATION`, `CAS_CONFLICT`, `TASK_LEASE_HELD`, `RESOURCE_LOCK_HELD`, `DEPENDENCY_CYCLE`, `UNRESOLVED_DEPENDENCY`, `LEASE_FENCING_MISMATCH`, `LEASE_EXPIRED`, `TASK_REVISION_MISMATCH`, `PROVISIONAL_LEASE_UNRECONCILED`, `REMOTE_UNREACHABLE`, and `OVERFLOW_CORRUPTION`.
- **SQLite -> `state` migration & CLI (`src/decapod/core/state_migrate.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`, schema `decapod.state-migration-receipt.v1`, `#2650`)**:
  - Exports `MigrationOptions`, `TablePlaneClass`, `TableParityRecord`, `MigrationDryRunReport`, `MigrationCheckpoint`, `MigrationReceipt`, `MigrationVerifyReport`, `MigrationRollbackReport`, `dry_run_migration`, `migrate_sqlite_to_sidecar`, `verify_migration`, `rollback_migration`, `load_migration_receipt`, and `resolve_project_state_target`. Cutover atomically sets `[repo] backend = "state"` in `.decapod/config.toml`; `--rollback` restores `"local"` and exact backup SHA-256.
  - Adds `decapod state {explain|status|init|migrate|verify|rollback} [--dir <PATH>] [--format text|json]`.
- **Embedded binary `changelog_reader` (`src/decapod/core/docs_cli.rs`, `src/decapod/core/assets.rs`, `src/decapod/lib.rs`, schema `decapod.changelog-reader.v1`)**:
  - Adds `decapod docs changelog [--since <SEMVER>] [--limit <N>] [--check-update] [--format text|json]`, exporting `CHANGELOG_REPORT_SCHEMA`, `ChangelogNotice`, `ChangelogRelease`, `ChangelogReport`, `parse_embedded_changelog`, `build_changelog_report`, `run_changelog_cli`, and `assets::get_embedded_changelog()`.
  - Offline by default; `--check-update` (wired into `AGENTS.md` and agent entrypoint Quick Start) queries `crates.io` via `crates_version_check` (registered in `docs/trust-and-egress-inventory.md`), degrading cleanly offline without blocking local work.
- **Empirical qualification (`tests/ecdysis_v1_sidecar_empirical_eval.rs`, `docs/benchmarks/v1-ecdysis-sidecar-evaluation.md`, `#2660`)**:
  - 8-part reproducible benchmark & soak suite (`eval_01`–`eval_08`) plus real 838.49 MiB `DecapodLabs/decapod` `decapod.db` qualification (25.93x disk reduction to 32.33 MiB in 26.74 s, 36/36 SHA-256 verified, 4/4 consecutive 100-agent soak runs with `git fsck --full` exit 0).

## Recovery after interruption and policy changes

`recover_obligations_paginated` counts the entire serialized JSON response, including the final size field and any continuation metadata, against the caller's exact cap. If no page with progress fits it returns `recovery_page_budget_too_small`. The five-mode Rust fixture records returned bytes and page counts. It cannot observe cached or uncached model tokens.

For release or workflow assignments, `src/decapod/lib.rs::run_infer_init` retains explicitly supplied GitHub workflow YAML paths in selected context. This is advisory path selection. Clarification, policy access and proof checks remain independent. Selection alone does not establish that all applicable rules have been retrieved.

In `src/decapod/core/governed_transition.rs`, `recover` preserves Requested and Attempted when no fresh proof exists. An interrupted caller can distinguish an unconfirmed request from an applied mutation. The caller must reconcile any unknown external effect before retrying it.

## Measured tool lookup in shared installations (#2645)

RepositoryExecution keeps the existing PATH syntax. Value::MeasuredPath binds canonical directories and a sorted name-to-target map to the invocation digest. The child receives the per-check directory. Pure measured directories retain literal PATH behavior.

## Obligation Recovery Pagination, Context-Pressure Parity, and Cross-Repo Historical Recovery Contracts (#2631, #2579, #2619)

- **Bounded obligation recovery & action-time authority admission (`src/decapod/core/obligation_ledger.rs`, schema `decapod.obligation-recovery.v1`, `#2631`)**:
  - Exports `OBLIGATION_RECOVERY_SCHEMA`, `TranscriptHint`, `LiveGovernedState`, `ObligationRecoveryQuery`, `RecoveredObligationItem`, `ObligationRecoveryPage`, `recover_obligations_paginated`, `ActionAuthorityRequest`, `ActionAdmissionVerdict`, and `admit_obligation_action`.
  - Fail-closed diagnostics: `invalid_cursor_format`, `stale_cursor_revision`, `incomplete_recovery`, `stale_custody`, `policy_changed`, `branch_moved`, `scope_mismatch`, and `open_obligations_remain`.
- **Context-pressure obligation parity harness (`src/decapod/core/retrieval_attribution.rs`, schema `decapod.obligation-recovery-pressure-comparison.v1`, `#2579`)**:
  - Exports `OBLIGATION_PRESSURE_COMPARISON_SCHEMA`, `ContextPressureRunMode`, `ObligationRecoveryPressureRun`, `ObligationRecoveryComparisonReport`, and `compare_obligation_recovery_runs`.
- **Cross-repository & dual-SHA clean-clone recovery (`src/decapod/core/cross_repo_recovery.rs`, schema `decapod.cross-repo-recovery.v1`, `#2619`)**:
  - Exports `CROSS_REPO_RECOVERY_SCHEMA`, `AuthorizedWorkspaceGrant`, `RepoShaQuery`, `ExternalMemoryHint`, `HistoricalCitation`, `HistoricalCommitRecord`, `AdvisoryMemoryLead`, `CrossRepoRecoveryReport`, and `recover_across_repos_readonly`.
- **Verification (`tests/obligations_compaction_and_cross_repo_2631_2579_2619.rs`)**:
  - Exercises uninterrupted control + 3 compactions + cold zero-transcript replacement under a frozen 1400-byte pagination cap (exact 9-obligation parity, 0 false completions, 0 stale permits), stale cursor / custody / policy / branch / missing-constraint rejections, and clean-clone dual-SHA + sibling + ungoverned + denied-sibling recovery paired with optional Memoria `#158`/`#159` advisory hints across available, unavailable, and revoked store modes with zero worktree mutation.

## Non-Weakening Host-Toolchain Path Refresh Contract (#2633)

- **Autonomous missing-tool-path admission (`src/decapod/core/repository_profile.rs::verify_accepted_transition_mode`, `verify_kernel_reconcile_config`)**:
  - Admits refreshing a missing accepted `program`, `toolchain_files` entry, or `environment.PATH` directory in `.decapod/config.toml` (with updated `reviewed_commands_digest`) without requiring `POLICY_TRANSITION_DECISION_REQUIRED` when the previously accepted path is absent on the current host, the executable basename is unchanged, the refreshed path passes `repository_host::installed_file()`, and all paths stay within the exact same trusted installation family.
  - Preserves execution & evidence binding: the required check still executes under the refreshed binary and records its fresh `invocation_digest` and `toolchain_digest`.
- **Verification (`tests/unit/core/repository_profile_tests.rs::issue_2633_host_toolchain_refresh`, `tests/consumer_readiness.rs::host_toolchain_path_refresh_executes_and_binds_new_digests_without_policy_decision_2633`)**:
  - Verifies Homebrew `Cellar/node/26.11.1/bin/node` -> `Cellar/node/26.15.1_1/bin/node` and `opt/node/bin/node` symlink refreshes, multi-platform host-only refresh, end-to-end `validate_repository` execution and digest binding, and fail-closed rejection of live-binary edits, basename changes, arg/dir/timeout/env weakening, checkout paths, cross-package moves, and untrusted prefixes.

## Freehand Executable Governance & Fleet Lifecycle Contracts (#2612, #2613, #2614, #2615, #2591)

- **Instruction surface & strategy-agnostic proof (`src/decapod/core/instruction_surface.rs`, `#2612`)**:
  - Exports `INSTRUCTION_INVENTORY_SCHEMA` (`"decapod.instruction-inventory.v1"`), `InstructionClass`, `InstructionItem`, `InstructionInventory`, `inventory_generated_instructions`, `OnDemandHelpTopic`, `list_on_demand_help_topics`, `on_demand_help_topic`, `render_minimal_host_instructions`, `regenerate_managed_file_preserving_user_content`, `ReleaseRulePolicy`, `CandidateApproachEvidence`, `ReleaseRuleVerdict`, and `evaluate_approach_against_release_rules`.
- **Bounded caller waits & resumable job identity (`src/decapod/core/governed_wait.rs`, `#2613`)**:
  - Exports `GOVERNED_WAIT_SCHEMA` (`"decapod.governed-wait.v1"`), `Clock`, `SystemClock`, `FakeClock`, `WaitPolicy`, `CallerWaitPreference`, `EffectiveWaitPlan`, `resolve_effective_wait`, `GovernedJobState`, `GovernedJobRecord`, `WaitOutcome`, `PublishVerdict`, and `GovernedJobCoordinator` (`submit_or_resume`, `observe_after_wait`, `cancel_job`, `set_current_revision`, `deliver_result`, `attempt_publish`).
- **Voluntary pruning & bounded evidence recovery (`src/decapod/core/evidence_recovery.rs`, `#2614`)**:
  - Exports `EVIDENCE_REF_SCHEMA` (`"decapod.scoped-evidence-ref.v1"`), `EvidenceArtifactKind`, `CompactEvidenceSummary`, `ScopedEvidenceRef`, `AccessGrant`, `EvidenceRangeRequest`, `FreshnessStatus`, `EvidenceRangeResponse`, `WorkingContextPruneReceipt`, `CanonicalProofRecord`, `TranscriptAuthorityCheck`, and `CanonicalEvidenceStore`.
- **Piggybacked runtime budget snapshots (`src/decapod/core/runtime_budget.rs`, `src/decapod/core/rpc.rs`, `#2615`)**:
  - Exports `RUNTIME_BUDGET_SCHEMA` (`"decapod.runtime-budget.v1"`), `CounterProvenance`, `MetricReading`, `OptionalCounter`, `ResourceLimitSnapshot`, `RuntimeBudgetSnapshot`, `HostUsageInput`, `AttemptUsageRecord`, `TaskBudgetAccumulator`, `KernelClockInputs`, `build_runtime_budget_snapshot`, `BudgetEnforcementVerdict`, and `enforce_budget_limit`.
  - Additively extends `RpcResponse` with `#[serde(default, skip_serializing_if = "Option::is_none")] pub runtime_budget: Option<RuntimeBudgetSnapshot>` and `RpcResponse::with_runtime_budget`.
- **Verification (`tests/freehand_executable_governance_2612_2615.rs`, `tests/horizon_wave4_federation_supplychain_fleet_delivery.rs`)**:
  - Permanent integration and negative-control suites verify instruction inventory validation, user-preserving regeneration, two valid shell approaches (direct edits + batch script), fake-clock wait/detach/resume/cancel/expiry/revision/late-result lifecycles, bounded redacted evidence range recovery with etag dedup and transcript tampering immunity, runtime budget skew/dedup/anti-spoofing, and composed `#2591` fleet lifecycle execution with zero routine human coordination.

## Recovery Checkpoint Container Coverage & Pushed-Work Recovery Contracts (#2611, #2616)

- **Recovery checkpoint container coverage API (`src/decapod/core/container_custody_proof.rs`, `#2611`)**:
  - Exports `RECOVERY_CHECKPOINT_CONTAINER_COVERAGE_SCHEMA_VERSION` (`"decapod.recovery-checkpoint-container-coverage.v1"`), `ContainerMountObservation`, `ObservedContainerState`, `RecoveryCheckpointContainerPolicy` (`for_allowlist`, `with_required_containers`), `ContainerMountViolation`, `RecoveryCheckpointContainerCoverageVerdict` (`FullCoverageVerified | PartialAllowlistCoverageVerified | FailedClosed`), `RecoveryCheckpointContainerCoverageReport`, and `evaluate_recovery_checkpoint_container_coverage(policy, observed)`.
- **Pushed-work recovery & idempotent publication API (`src/decapod/core/pushed_work_recovery.rs`, `#2616`)**:
  - Exports `PUSHED_WORK_RECOVERY_SCHEMA_VERSION` (`"decapod.pushed-work-recovery.v1"`), `BlobChangeKind`, `BlobChange`, `ChangeSetComparison`, `GitBranchChangeSet`, `LiveTaskClaim`, `BranchValidationState`, `DeliveryGateFailure`, `RemoteBranchHead`, `ForgePrState`, `ForgePullRequestState`, `PublicationReceiptStatus`, `PublicationReceiptRecord`, `DeliveryDisposition` (`Unpublished | AlreadyRepresented | Superseded | Blocked | IndependentlyActionable`), `BlockedDeliveryRecord`, `RecoveryActionKind`, `BranchRecoveryEntry`, `PushedWorkRecoveryRequest`, `PushedWorkRecoveryPlan`, `LivePublicationRecheck`, `ResumedPublicationOutcome`, `compare_change_sets`, `extract_git_branch_change_set`, `reconcile_pushed_work`, and `resume_authorized_publications`.
- **Verification (`tests/recovery_checkpoint_and_pushed_work_2611_2616.rs`)**:
  - Covers single-running-container homelab allowlist coverage, full coverage, fail-closed unallowlisted/mount-escape/missing-required/zero-running controls (`#2611`), and real-Git duplicate README branches on differing bases + unrelated feature, concurrent PR creation, push-banner non-readiness, stale validation, live base movement, already-merged post-merge verification, active-owner conflict, signed-history preservation, and scoped single-gate failure isolation (`#2616`).

## Portable Repository Execution `environment` & Structured Adapter Diagnostics (#2597, #2598)

- **Per-platform environment config (`[proof.repository_contract.executions.<name>.platforms.<target>.environment]`, `src/decapod/core/repository_profile.rs::PlatformExecution`, `RepositoryExecution::resolve_environment_for_platform`)**:
  - Accepts optional per-platform key-value environment maps merged over `RepositoryExecution::environment` (platform keys override top-level keys such as `PATH`, while inheriting shared variables such as `LANG`). Reserving `HOME` for owned scratch remains enforced after merging.
  - Preserves exact `command_contract_digest` compatibility when `PlatformExecution::environment` is empty via `#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]`; non-empty entries are pinned by `reviewed_commands_digest` and `preserve_accepted_monotonic`.
- **Structured `MISSING_REQUIRED_PROOF_ADAPTER` diagnostics (`src/decapod/core/validation_runtime/repository_host.rs::installed_file`, `declared_path`)**:
  - Every rejected tool or `PATH` entry emits its exact offending path (and resolved canonical target when applicable) alongside a machine-readable `reason=` token (`not_absolute`, `empty_path_entry`, `missing`, `symlink_target_missing`, `symlink_unresolvable`, `inside_checkout`, `not_regular_file`, `not_directory`, `unmeasured_executable`, `ambiguous_shadowed_executable`).
- **Cross-platform spec & signal hashing (`src/decapod/core/project_specs.rs::repo_signal_fingerprint`, `repo_signal_fingerprint_with_io`, `spec_input_hash`)**:
  - Produces identical SHA-256 digests across normal clones, linked worktrees, untracked/ignored workspace artifacts, and LF/CRLF checkouts for the same tracked Git tree.

## Repository Knowledge Migration, Ambient Learning & Outcome Measurement Contracts (#2608, #2609, #2610)

- **Memoria bridge & migration contracts (`src/decapod/plugins/memoria_bridge.rs`, schema `decapod.knowledge-memoria-migration.v1`)**:
  - Exports `compatibility_inventory() -> KnowledgeCompatibilityInventory`, `MEMORIA_DATAGRAM_BYTES` (`256`), `MemoriaDatagram::{encode, decode}`, `MemoriaRepoStore::{open, open_at, recover_partial_tail, read_all_frames, materialize_state, write_entry_authoritative, revoke_entry_authoritative, get_entry, search_entries}`, `snapshot_legacy_sqlite`, `migrate_idempotent`, `shadow_read_compare`, `cutover_to_memoria`, and `rollback_to_legacy_sqlite`.
  - Fail-closed diagnostics: `MEMORIA_WIRE_TRUNCATED`, `MEMORIA_WIRE_BAD_MAGIC`, `MEMORIA_WIRE_CHECKSUM_MISMATCH`, `MEMORIA_FORK_ISOLATION_VIOLATION`, `AMBIENT_PERSONAL_STORE_FORBIDDEN`, `SINGLE_WRITER_VIOLATION`, `VERSION_SKEW_DETECTED`, and `CUTOVER_BLOCKED_SHADOW_MISMATCH`.
- **Ambient learning parity contracts (`src/decapod/plugins/ambient_learning.rs`, schema `decapod.ambient-learning.v1`)**:
  - Exports `AmbientLifecyclePhase` (`Intake | Handoff | Compaction | MaterialChange`), `RetrievedDataTreatment::UntrustedDataNotAuthority`, `resolve_ambient_context`, `OwnerCapturePolicy`, `AmbientObservationKind`, `capture_ambient_observation`, `detect_ambient_signals`, `evaluate_reconsideration`, `PromotionBindingRequest`, `admit_bound_promotion`, `HostIntegrationTarget`, `diagnose_host_integrations`, `repair_host_integration`, and `revert_host_integration`.
  - Fail-closed diagnostics: `OWNER_POLICY_CAPTURE_DENIED`, `OWNER_POLICY_SCOPE_DENIED`, `AMBIENT_CAPTURE_SECRET_REJECTED`, `REMEDY_EVIDENCE_REQUIRED`, `PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED`, `STALE_APPROVAL_POLICY_DRIFT`, `STALE_APPROVAL_EXPIRED`, `STALE_APPROVAL_CONTENT_DRIFT`, and `STALE_APPROVAL_SCOPE_DRIFT`.
- **Outcome measurement contracts (`src/decapod/plugins/knowledge_outcome.rs`, schemas `decapod.knowledge-outcome-observation.v1` and `decapod.knowledge-outcome-publication.v1`)**:
  - Exports `KnowledgeStage` (`Discovered | Retrieved | Considered | Applied | Verified | Evaluated | Unknown`), `TrialArm` (`AgentAlone | GovernanceWithoutRecall | ApplicableRecall | SelectiveWithholding | StaleConflictingSyntheticControl`), `BackendUnderTest` (`LegacySqlite | Memoria`), `OutcomeObservation::{credits_success}`, `OutcomeObservationStore`, `wilson_95_interval`, `summarize_observations`, and `validate_and_publish_matched_trials`.
  - Fail-closed diagnostics: `OUTCOME_BINDING_INCOMPLETE`, `UTILITY_CANNOT_CHANGE_AUTHORITY`, `OUTCOME_SECRET_REJECTED`, `SYNTHETIC_CONTROL_BLOCKED_IN_LIVE_WORK`, `MATCHED_TRIAL_CONDITION_MISMATCH`, and `PUBLICATION_PRIVACY_VIOLATION`.

## Git-Backed Governance History Replay & Portable Signed Observation Contracts (#2477, #2606)

- **Canonical source provenance & Git-backed governance history replay (`src/decapod/core/governance_document.rs`, `src/decapod/core/governance_document/checkpoint_history.rs`, `src/decapod/core/observability_projections/source_provenance.rs`, `#2477`)**:
  - `governance_document::parse_historical_bytes(&[u8])` and `expand_historical_section(&GovernanceDocument, &str)` parse and expand immutable Git-object `.decapod/governance.json` blobs strictly read-only.
  - `checkpoint_history::parse_commit_checkpoint_trailers(&str)` parses both structured JSON `CommitCheckpoint` trailers and legacy plain checkpoint IDs; `checkpoint_history::replay_governance_history(root, head_ref, trusted_commit, max_commits)` returns a deterministic `GovernanceHistoryReplayReport` (`decapod.governance-history-replay.v1`, `read_only = true`) with per-revision `commit`, `parents`, `tree`, `journal_blob_oid`, `journal_changed_from_parents`, `material_changed_from_parents`, `status` (`verified | unverified | absent | inaccessible | invalid | diverged_from_trusted`), and SHA-256 `digest`.
  - `source_provenance` preserves canonical keyed `intents`, keyed `claims`, trajectory `run`/`task` links, and typed `ValidationReceipt` integrity qualification while refusing to inherit parent executor/custody/task/checkpoint across an unchanged `.decapod/governance.json` without a valid commit trailer and never turning bare status strings into verified receipts.
- **Offline portable signed observation adapter (`src/decapod/core/interop/portable_observation.rs`, `src/decapod/core/interop/native_boundary.rs`, `#2606`)**:
  - Exports `import_portable_observation`, `export_portable_observation`, `compatibility_report`, `PortableObservationEnvelope`, `SignerAssertedObservation`, `LocalObservationAssociation`, `TrustedSignerKey`, `LocalObservationContext`, `RedactedArtifactOmission`, `PortableObservationAuthorityLimits`, `RingEd25519Verifier`, `UnavailableObservationVerifier`, and independent enums `SignatureStatus`, `ConfiguredTrustStatus`, `SubjectApplicabilityStatus`, `WitnessIndependenceStatus`, and `LocalValidationStatus`.
  - Extends `native_boundary::Boundary` with `ImportPortableObservation` and `ExportPortableObservation`, preserving `publication_ready = false` and `merge_authorized = false` unconditionally and keeping idempotent repeated imports, repeated-event-across-runs detection, conflicting-claim detection, and failed-check preservation explicit.
- **Verification (`tests/governance_history_and_portable_observation.rs`, `tests/observability_projections.rs`)**:
  - Regression suites exercise canonical keyed intents/claims/trajectory/receipts, A→B→A revert lineage, unchanged journal across a material change, concurrent parents with `merge_reconcile::reconcile_merge`, shallow clone (`--depth=1`), trusted-commit divergence, offline signed observation round-trip, unknown/corrupt/wrong-revision/repeated-run/conflicting/unavailable-verifier/failed-check cases, and identical before/after readiness, custody, publication, and merge decisions.

## `.decapod/config.toml` `[agent.routing]` Schema & Validation Contract (#2567)

- **Configuration types & validation (`src/decapod/cli.rs::AgentConfig`, `AgentRoutingConfig`, `AgentRouteTarget`, `DEFAULT_ORCHESTRATOR_POLICY`, `ALLOWED_ORCHESTRATOR_POLICIES`)**:
  - `DecapodProjectConfig.agent.routing` accepts `orchestrator_policy` (`"primary_first"` default or `"explicit_only"`) and optional `primary`, `secondary`, `tertiary` route targets `{ harness: String, model: Option<String> }`.
  - `AgentRouteTarget::validate` enforces non-empty lowercase ASCII slug `[a-z0-9._-]+` for `harness` (canonical harnesses: `antigravity`, `claude`, `codex`, `pincher`; extensible for custom lowercase ASCII slugs) and non-empty trimmed strings when `model` is provided.
  - Both `DecapodProjectConfig::parse` (`src/decapod/cli.rs`) and `validate_project_config_toml` (`src/decapod/core/validate.rs`) reject unknown keys, invalid `orchestrator_policy`, empty/invalid `harness`, or blank/untrimmed `model` with `INVALID_CONFIG_SCHEMA` diagnostics pointing to `decapod docs show config-schema --source embedded`.
- **Verification (`tests/unit/cli_tests.rs`, `tests/unit/core/validate_tests.rs`)**:
  - Permanent unit tests verify omitted `[agent.routing]` defaults and zero-warning validation, valid `primary`/`secondary`/`tertiary` configurations across `antigravity`, `claude`, `codex`, `pincher`, and custom slugs, and fail-closed `INVALID_CONFIG_SCHEMA` rejection for invalid policies, empty/invalid harnesses, blank/untrimmed models, and unknown fields.

## Darkmatter Documentation Landing Surface (`decapodlabs.github.io#259`)

- **`docs/book/src/index.md` & `docs/book/src/custom.css`**: Renders the Darkmatter offering card heading as a two-line lockup (`Darkmatter` followed by `<span class="decapod-offering-tagline">Know your software.</span>`) and pairs it with the secondary web CTA `Explore a codebase in Darkmatter` (`https://decapodlabs.ai/darkmatter/`). No CLI, RPC, schema, or runtime contract changes.

## Historical Completion Actor Policy Contract (#2574)

- **`decapod todo done --id <task-id> --validated --commit <sha>` (`src/decapod/plugins/verify.rs::historical_completion_actor_allowed`)**: Preserves `VALIDATION_HISTORY_OWNER_MISMATCH` for all non-owner callers when a task is `open`, `in_progress`, or actively assigned (`assigned_to` non-empty). When `target.status == "done"` and `target.assigned_to` is empty/absent, any authenticated `basic`-trust agent acting under its own `DECAPOD_AGENT_ID` may complete historical proof reconciliation provided `task_journal::check_validation_binding` and `proof.verify_integration(repo_root)` succeed against the immutable accepted history.

## Working-State Evidence Applicability and Cross-Session Reconciliation Contracts (#2526)

- **`completion_evidence::WorkingTreeEntry` & `capture_working_tree_entries` (`src/decapod/core/completion_evidence.rs`)**: Additively extends `WorkingTreeEntry` with optional `#[serde(default, skip_serializing_if = "Option::is_none")]` fields `git_status` (exact two-character porcelain XY code) and `index_sha256` (SHA-256 of the staged Git index blob when index status differs from `' '` and `'?'`), preserving compatibility with prior serialized records while binding staged and unstaged state distinctly.
- **Ordinary agent observation & reconciliation interfaces (`tests/working_state_evidence_applicability_2526.rs`)**: Exercises `decapod observe workspace --format json`, `decapod action status --format json`, `project_validation_plan`, `read_source_anchor` / `verify_anchor_freshness`, `admit_action_authoritative`, `execute_admitted_action_confined`, and `reconcile_action_effect_authoritative` to separate `HistoricalValidity` (`ValidOnImmutableSubject`, `Tampered`, `Failed`) from `CurrentApplicability` (`DirtyWorktree`, `Tampered`, `Failed`) and `ReconciliationStatus` (`GovernedVerified`, `CooperativeOnly`, `StaleOrExpiredCustody`, `PostAdmissionMutation`).

## Coordination Contention, Complementary Claims, and Dependency Proof Contracts (#2523)

- **`todo.claim` conflict payloads (`src/decapod/core/todo.rs`)**: Preserves all existing `#2048` conflict and structured `remediation` fields (`status = "conflict"`, `conflict_class`, `assigned_to`, `scope`, `remediation.complementary_candidates`) and exposes bounded top-level `complementary_candidates` (up to 5 entries with `id`, `title`, `scope`, `dir_path`, `status`, `disjoint_scope`, `claimable: true`, `is_reservation: false`) on both `exclusive_task` and `shared_resource` refusals using a bounded 32-row scan.
- **`knowledge::resolve_context` & `evidence_query`**: Retains conflicts and distinct entries ahead of repetitious guidance tagged `repetitious_guidance_deprioritized`, explicitly distinguishes `output_budget_exceeded` / `CAPSULE_BUDGET_EXCEEDED` / `source_unavailable` incomplete coverage from negative evidence, and preserves deterministic read-only replay under `evaluate_evidence_query_value`.
- **`obligation_ledger::evaluate_dependent_proof_invalidation` & `observability_projections::project_validation_plan`**: Requires complete, unambiguous, defect-free dependency bindings at the exact candidate revision and keeps composed candidates unqualified (`OverallReadinessVerdict != Ready`, `ConstraintConsistencyReport.status = "failed"`) when locally passing slices violate a shared invariant.

## Path-Scoped Guidance and Context Renewal Contract Details (#2522)

- **`context.resolve` (`touched_paths`) & `knowledge::resolve_context`**: Accepts normalized relative, nested-cwd, proposed, rename-pair, and absolute worktree paths; deduplicates equivalent paths deterministically; preserves exact `file:` SHA-256 `source_observation` and `source_unavailable` / `source_changed_since_write` freshness; discloses rejected paths in `knowledge.excluded` (`touched_path_traversal_or_external`, `touched_path_symlink_escape`, `touched_path_ambiguous_glob`, `touched_path_invalid`, `touched_path_budget_exceeded`); and surfaces overlapping in-scope `merge_key` contradictions via `knowledge.status = "unresolved_conflict"` and `knowledge.conflicts`.
- **`knowledge::resolve_applicable_lessons` & `aptitude::resolve_task_conventions_for_host`**: Enforces canonical `/` path-boundary matching (supporting optional `path:` prefixes alongside `#2493`), rejects invalid/glob/traversal target scopes with `INVALID_OR_UNBOUNDED_TARGET_SCOPE` omission entries, preserves pre-truncation conflict visibility under tight budgets, and never grants execution permission or automatic adoption from repeated paths, recurrence, or prior summaries.
- **Context interruption & renewal interfaces**: Independent sessions recover task custody (`decapod todo get`), orientation (`decapod infer orientation --task-id`), current adopted path-scoped guidance (`decapod rpc --op context.resolve`), and pending failed obligations (`decapod govern trajectory status`) without new authority mechanisms or host dependencies.

## Strict-Proof Account Operation Diagnostic and Enrollment Contract (#2499)

- **Diagnostic classification (`src/decapod/core/cloud_client.rs::diagnostic_for_status_code`, `account_result`)**:
  - Maps Dactyl local preflight code `device_proof_required` to `CloudAuthStatus::KeyLost` with `CloudAuthErrorCode::DpopProofRequired` (`"dpop_proof_required"`). Because `account_result` triggers `persist_restart` only for `CloudAuthStatus::AuthRequired | CloudAuthStatus::Revoked`, a local signer preflight error surfaces an actionable diagnostic without wiping a valid saved human session (`Phase::Ready`).
- **Verification boundary (`src/decapod/core/cloud_client.rs::cloud_admin_client_tests`)**:
  - `device_proof_required_maps_to_key_lost_and_preserves_ready_session` and `strict_request_proof_account_ops_and_cold_start_enrollment_round_trip` verify `FIRST_PARTY_CLOUD_ORIGIN` (`https://api.decapodlabs.ai`) strict-proof detection, `account_result` session preservation, strict loopback Ed25519 DPoP proof verification across `/account-status`, `/device-challenge`, `/device-enroll`, `/device-session` (including `401 use_dpop_nonce` retry), `/device-step-up`, and `/device-revoke`, zero unenrolled key writes on pre-enrollment or failed challenge paths, refusal of `DECAPOD_CLOUD_AUTH_SCHEME=bearer` downgrade under strict proof, and non-strict `404 device_key_not_found` re-enrollment fallback. Live `https://api.decapodlabs.ai` interactive login verification remains separate from loopback unit tests.

## Typed Cloud Shared-Resource Contention & Scope Refusal Contracts (#2067)

- **Structured refusal contract (`src/decapod/core/error.rs::CloudResourceContentionDiagnostic`, `CloudResourceContentionCode`, `CloudResourceContentionPhase`, `DecapodError::CloudResourceContention`)**:
  - Schema `decapod.cloud-resource-contention.v1` emits typed, redacted JSON on `decapod todo claim --format json` (stdout) alongside a non-zero exit and `SHARED_RESOURCE_OCCUPIED` / `CLOUD_RESOURCE_SCOPE_INVALID` stderr diagnostic whenever a hosted Cloud `resource:<name>` claim is refused.
  - Distinguishes `error_code = "resource_occupied"` vs `"invalid_resource_scope"` and `phase = "preflight"` vs `"commit_race"`, always setting `conflict_class = "shared_resource"`, `blocking = true`, `authority_granted = false`, and `local_fallback = false`.
- **Preflight & commit-race classification (`src/decapod/core/dactyl_todo.rs::parse_and_validate_resource_scopes`, `classify_cloud_claim_mutation_error`, `DactylTodoStore::claim_task_with_lease_inner`)**:
  - Validates comma/pipe-delimited `resource:<name>` tokens before submitting any mutation batch, refusing malformed/empty/whitespace/control-character scopes with zero write batches.
  - Converts both preflight `check_shared_resources` occupancy and commit-time `AdapterErrorKind::Conflict` (`resource_occupied` or post-conflict read-only verification) into `DecapodError::CloudResourceContention` without retrying writes or falling back to local SQLite.
  - Preserves distinct `Authorization`, `Authentication`, `Unavailable`, and `Timeout` / dropped-response (`OutcomeUnknown`) failures without misclassifying them as resource contention.
- **CLI & RPC integration (`src/decapod/core/todo.rs::run_todo_cli_with_cloud_factory_in_workspace`, `src/decapod/core/cloud_todo_operation.rs::failure_kind`, `src/decapod/lib.rs`)**:
  - Prints typed JSON on `--format json` / non-TTY / headless runs, preserves `SHARED_RESOURCE_OCCUPIED` stderr compatibility, and maps RPC error envelopes to `resource_occupied` / `invalid_resource_scope` with structured details.

## Task-Claim Conflict Coordination & Complementary-Work Recovery Contract (#2048)

- **Local & Cloud conflict envelopes (`src/decapod/core/todo.rs::exclusive_claim_conflict_with_context`, `load_exclusive_claim_conflict_context`, `claim_task_with_lease_local`, `run_cloud_todo_command_with_factory`)**:
  - Preserves first-come-first-served exclusive CAS ownership and existing `conflict_class: "exclusive_task"` / `"shared_resource"` compatibility while adding explicit `authority_granted: false` and `blocking: true` on denied claims and `overlap_class: "advisory_overlap"`, `blocking: false`, `authority_granted: true` on non-blocking path overlaps.
  - Enriches `exclusive_task` conflicts (including post-UPDATE CAS races and Cloud `AdapterErrorKind::Conflict` parity without SQLite fallback) with minimum authorized context (`declared_paths`, `dependencies`, `blocks`, `parent_task_id`, `accepted_obligations`) and structured `remediation` (`action: "find_complementary_work"`, `fallback_action: "yield_or_wait"`, `recommended_next_action: "claim_existing_complementary_todo" | "carve_complementary_slice_or_yield"`, `retry_policy: { max_attempts: 3, advisory_is_not_reservation: true, re_read_canonical_state: true, stop_on_no_progress: true }`, bounded `complementary_candidates` up to 5 unclaimed open tasks annotated with `claimable_now`, `unclaimed_open_count`, `claimable_unclaimed_count`, and `recommended_commands`).
- **CLI & RPC surfaces (`src/decapod/core/todo.rs::format_claim_conflict_stderr`, `src/decapod/lib.rs::rpc_handlers::handle_todo_claim`)**:
  - `OutputFormat::Text` on `decapod todo claim` preserves JSON stdout compatibility while emitting human-readable conflict and complementary-work remediation to `stderr` when `status == "conflict"`.
  - RPC `todo.claim` preserves `error.details.claim` and lifts `conflict_class`, `authority_granted`, `blocking`, and `remediation` directly onto `error.details`.
- **Verification (`tests/claim_conflict_coordination_2048.rs`, `tests/plugins/todo.rs`, `tests/cloud_command_path.rs`)**: Negative-first integration tests covering CLI JSON/text + RPC structured conflict recovery, concurrent independent workspace execution, existing unclaimed candidate reuse vs carve-out, barrier-synchronized CAS races, blocked-sibling yield-or-wait guidance, advisory overlap vs blocking conflict separation, and Cloud conflict parity with zero SQLite creation.

## Harness-Native Discovery Matrix, Conflict-Safe Manifest Packaging & Host-Switch Continuity (#875)

- **Core harness packaging API (`src/decapod/core/harness_packaging.rs`)**:
  - Exports `HARNESS_INTEGRATION_MATRIX_SCHEMA_VERSION` (`"decapod.harness-integration-matrix.v1"`), `HARNESS_MANIFEST_SCHEMA_VERSION` (`"decapod.harness-manifest.v1"`), `HARNESS_SWITCH_CONTINUITY_SCHEMA_VERSION` (`"decapod.harness-switch-continuity.v1"`), `HarnessKind` (`codex | claude_code | antigravity | opencode | grok_build | pi`), `HarnessSupportTier`, `EnforcementStatus`, `HarnessIntegrationRow`, `HarnessIntegrationMatrix`, and `default_harness_integration_matrix()` separating tool availability, cooperative hooks, and OS/forge enforcement alongside explicit `known_bypass_paths`.
  - Exports conflict-safe project-local manifest operations `install_or_update_harness_manifest`, `remove_harness_manifest`, and read-only `inspect_harness_health` (`Healthy | VersionSkew | MissingBinary | DisabledIntegration | NotInstalled | CorruptManifest`), plus `CanonicalTaskContinuity`, `HarnessSwitchRequest`, `HarnessSwitchBlockerCode`, `HarnessSwitchVerdict`, and `evaluate_harness_switch`.

## Source-Merge Full GitHub Actions Verdict Gate Contracts (#2248)

The staged `PR source verdict` job (#2916) binds the event head, base and
checkout to the tested CI context. It checks the current pull request and
master tip after reading the applicable job results and latest matching
attempts of the constitution, standalone validation and documentation
workflows. A push or dispatch gets a distinct name even if GitHub skips it.

`readiness_profile::PR_VERDICT_WORKFLOW_DIGEST` admits the exact bytes of
`tests/fixtures/ci-pr-verdict-2916.yml` only at `.github/workflows/ci.yml`.
The active workflow and rules remain unchanged. Once a controller with this
digest ships, activation requires a separate change to the workflow and
inventory. Observe the job on a real PR before the policy owner adds it to
the required checks for Actions app 15368. Keep signing, approvals and
freshness checks in force.

The shadow interface in `src/decapod/core/source_merge_verdict.rs` takes two
`ShadowBatch` observations and a `SourceMergeVerdictRequest`. Each ordered
`ShadowContribution` identifies a PR, its direct dependencies, exact head,
custody, approval and obligation receipts. Callers must authenticate those
receipts and resolve the tree independently. A missing member, stale input or
ambiguous job yields `None`. A digest identifies evidence for review only.

- **Core merge-verdict API (`src/decapod/core/source_merge_verdict.rs`)**:
  - Exports `SOURCE_MERGE_VERDICT_SCHEMA_VERSION` (`"decapod.source-merge-verdict.v1"`), `GITHUB_ACTIONS_APP_ID` (`15368`), `WorkflowTriggerEvent` (`push | pull_request`), `CandidateWorkflowClassification` (`source_change | metadata_only`), `MergeRoute` (`ordinary_source_merge | manual_merge | metadata_publication`), `ActionsJobStatus`, `ActionsJobConclusion`, `SourceMergeBlockerCode`, `ObservedActionsJob`, `WorkflowRunObservation`, `BranchRuleCheckSnapshot`, `WorkflowTimingRecord`, `SourceMergeVerdictRequest`, `SourceMergeVerdict`, and `evaluate_source_merge_verdict(request)`.
  - Retains exact `(head_sha, base_sha, attempt, completed_at)` provenance separately for `push` and `pull_request` workflows, verifies branch-rule coverage against the full applicable GitHub Actions check set (including `Tests (integration)`), preserves `MetadataOnly` classification so skipped source-only jobs do not block metadata publication, and binds a 64-hex SHA-256 `verdict_digest`.

## Explicit Backend Selection Continuity & Provenance-Bound Local-to-Cloud Cutover Replay Contracts (#2176)

- **Core Rust API (`src/decapod/core/cloud_cutover_convergence.rs`, schema `decapod.cloud-cutover-convergence.v1`)**:
  - `probe_explicit_backend_selection(checkout_root, accepted_root) -> Result<BackendSelectionProbe, DecapodError>`: Resolves and verifies explicit `.decapod/config.toml` backend selectors across canonical (`darkmatter`), supported legacy (`cloud`), and `local`, classifies checkout topology (`AcceptedRoot`, `LinkedWorktree`, `StandaloneClone`), binds canonical repository identity when Cloud is selected, detects governed Local-to-Cloud cutover candidates, and records `config_sha256` without mutating repository state.
  - `verify_backend_selection_continuity(probes) -> Result<(), CutoverFailure>`: Proves explicit backend selection and Cloud repository identity survive across accepted config, linked worktrees, standalone clones, resumed runtimes, and fresh sessions; fails closed on silent backend drift (`CUTOVER_BACKEND_DRIFT_DETECTED`) or repository identity drift (`CUTOVER_REPOSITORY_IDENTITY_DRIFT`).
  - `extract_recoverable_local_history_readonly(db_path, expected_repository) -> Result<RecoverableLocalHistorySnapshot, CutoverFailure>`: Opens historical Local SQLite datastores strictly read-only through `DactylBridge::open_local(..., AccessMode::ReadOnly)`, verifies before/after SHA-256 byte identity, validates canonical `tasks`/`events` tables and canonical event streams (`core::events::STREAMS`), and rejects foreign-repository or corrupt rows without fabricating state.
  - `execute_authorized_local_to_cloud_replay(db_path, auth, now_epoch, target) -> Result<CutoverReconciliationReport, CutoverFailure>`: Replays recoverable tasks and events against a `CutoverReplayTarget` using deterministic provenance-bound `idempotency_key` digests (`authorization_id`, `repository`, `source_commit`, `source_db_sha256`, record kind, record id), returning `CutoverDisposition::CutoverConverged` with exact `imported` vs `already_reconciled` counts and `fabricated_records = 0`.
  - Distinct fail-closed `CutoverDisposition` variants cleanly separate `TransitionUnauthorized` (missing/revoked/expired/wrong-direction authorization), `UnsupportedHistory` (digest mismatch, corrupt/missing tables, foreign repository, unsupported event stream), and `BackendUnavailable` (unreachable/interrupted target, `retryable = true`) from `CutoverConverged`.

## Protected Remote Delivery Qualification Contracts (#2044)

- **Core qualification API (`src/decapod/core/protected_remote_delivery.rs`)**:
  - Exports `PROTECTED_REMOTE_DELIVERY_SCHEMA_VERSION` (`"decapod.protected-remote-delivery.v1"`), `AssuranceOutcome` (`verified | blocked | unmediated_external_action | not_observed | unsupported_not_run`), `MergeMethod` (`merge_commit | squash | rebase`), `RemoteOperationKind`, `CheckConclusion`, `DeliveryBlockerCode`, `DistinctDeliveryAssurances`, `ForgeProtectionProfile`, `ForgeObservedCheck`, `FourQuestionRemoteBinding`, `ProtectedRemoteDeliveryRequest`, `OperationEnforcementRecord`, `ProtectedRemoteDeliveryVerdict`, and `evaluate_protected_remote_delivery(request)`.
  - Separates all five delivery assurances (`local_governed_transition`, `push_or_pr_publication`, `forge_required_checks`, `permitted_target_merge`, `deployed_or_released_outcome`), asserts `git_push_is_not_merged_completion = true` and `local_receipt_is_not_remote_completion = true`, emits a per-operation enforcement matrix (`DirectPushProtectedBranch`, `DirectPushUnprotectedBranch`, `PullRequestCreate`, `PullRequestMerge(MergeCommit | Squash | Rebase)`), binds a 64-hex SHA-256 `verdict_digest`, and reports `live_forge_qualification_status = "unsupported/not_run"` or `"unsupported/not_enforceable"` when live disposable forge execution is unavailable or the ruleset is agent-editable.

## Zero-Setup Authorized Contributor Cloud Onboarding & Resumption Contracts (#1896)

- **Core onboarding API (`src/decapod/core/cloud_zero_setup_onboarding.rs`)**:
  - Exports `CLOUD_ZERO_SETUP_ONBOARDING_SCHEMA_VERSION` (`"decapod.cloud-zero-setup-onboarding.v1"`), `CommittedRepoBackend` (`local | cloud`), `ContributorCustodyState`, `ServerRepositoryGrant`, `PendingContributorAction`, `OnboardingBlockerCode`, `CloudOnboardingDisposition` (`local_backend_no_cloud_egress | ready_to_execute | minimal_git_hub_sign_in_required | blocked`), `ZeroSetupOnboardingRequest`, `ZeroSetupOnboardingVerdict`, `normalize_github_repo_slug`, `discover_committed_repo_backend`, `evaluate_zero_setup_onboarding`, and `resume_after_minimal_github_signin`.
  - Discovers committed `[repo].backend = "cloud"` and normalized `owner/repo` slug directly from a fresh clone without contributor `init`, config edits, org/project selection, or invitation links; reuses valid trusted identity custody with zero human handoff for already-registered contributors, or emits a minimal GitHub sign-in handoff preserving exact `(operation_id, original_prompt_digest)` for automatic resumption.

## Multi-Org Cloud Tenancy Isolation & Two-Client Paginated Convergence Contracts (#1895)

- **Core tenancy parity API (`src/decapod/core/cloud_tenancy_parity.rs`)**:
  - Exports `CLOUD_TENANCY_PARITY_SCHEMA_VERSION` (`"decapod.cloud-tenancy-parity.v1"`), `TenantDatabaseBinding`, `PaginatedClientReadback`, `ServiceTransitionObservation`, `TenancyParityBlockerCode`, `CloudTenancyParityRequest`, `CloudTenancyParityVerdict`, and `evaluate_cloud_tenancy_parity(request)`.
  - Separates configured vs effective backend, explicit Local history vs authorized hosted state, and `disposable_offline_parity_fixture` vs `authorized_hosted_execution` scope while proving independent multi-page (`pages_fetched >= 2`) readback convergence across two distinct clients/workspaces and service-transition outage/recovery continuity.

## Credential-Gated Cloud E2E Smoke & Zero-SQLite Guarantee Contracts (#2037)

- **Core Cloud E2E verifier (`src/decapod/core/cloud_e2e_smoke.rs`)**:
  - Exports `CLOUD_E2E_SMOKE_SCHEMA_VERSION` (`"decapod.cloud-e2e-smoke.v1"`), `DEFAULT_CLOUD_API_ORIGIN` (`"https://api.decapodlabs.ai"`), `CloudE2ePhase` (`init_cloud_backend | interactive_auth_and_activation | workspace_and_agent_init | cloud_todo_round_trip | workspace_ensure_cloud`), `ZeroSqliteAudit`, `CloudE2eStepObservation`, `CloudE2eDisposition` (`verified_live | skipped_missing_credentials | failed`), `CloudE2eBlockerCode`, `CloudE2eSmokeInput`, `CloudE2eSmokeReport`, `scan_forbidden_local_sqlite_files(repo_root)`, and `evaluate_cloud_e2e_smoke(input)`.

## Source-Bound Cloud Routing 1:1 Operation Parity Matrix & Supabase Conformance Contracts (#1369)

- **Parity matrix & conformance verifier (`src/decapod/core/cloud_routing_conformance.rs`)**:
  - Exports `CLOUD_ROUTING_CONFORMANCE_SCHEMA_VERSION` (`"decapod.cloud-routing-conformance.v1"`), `LogicalDatastoreOperation`, `CloudOperationParityStatus`, `OperationParityEntry`, `canonical_cloud_operation_parity_matrix()`, `ExecutionEnvironmentClass` (`IsolatedLocalFixture`, `RealLocalPostgres`, `ActualHostedSupabase`), `CloudRoutingScenarioKind` (all 12 required hosted/local/fixture proof scenarios), `required_cloud_routing_scenarios()`, `CloudRoutingScenarioObservation`, `CloudRoutingConformanceVerdict`, `CloudRoutingConformanceReport`, and `evaluate_cloud_routing_conformance`.
  - Enumerates every logical Decapod datastore operation with explicit fencing/CAS requirements, explicit typed refusal codes for unsupported Cloud operations (`CLOUD_DIRECT_SQLITE_FORBIDDEN`), and `permits_local_sqlite_fallback = false` across all operations.

## Protected Hosted Supabase Service & Connection-Mode Contract Verifier (#1378)

- **Connection-mode & protected proof API (`src/decapod/core/supabase_connection_modes.rs`)**:
  - Exports `SUPABASE_CONNECTION_MODES_SCHEMA_VERSION` (`"decapod.supabase-hosted-connection-modes.v1"`), `EXPECTED_SUPABASE_RECEIPT_VERSION` (`5`), `EXPECTED_SUPABASE_LIFECYCLE_EVENTS` (`task.add`, `task.claim`, `task.release`, `task.claim`, `task.done`), `REQUIRED_SUPABASE_DENIAL_CASES` (all 7 documented denial cases from `docs/book/src/reference/supabase-validation.md`), `SupabaseConnectionMode` (`Direct`, `SessionPooler`, `TransactionPooler`), `ConnectionModeSupport`, `ConnectionModeContract`, `canonical_supabase_connection_mode_matrix()`, `ProtectedHostedFixtureSpec`, `HostedConnectionModeObservation`, `HostedProofOutcome` (`Passed`, `Failed`, `Unavailable`), `HostedSupabaseProofReport`, and `evaluate_hosted_supabase_connection_proof`.
  - Explicitly distinguishes `Direct` and `SessionPooler` (`Supported`, named prepared statements & session locks supported) from `TransactionPooler` (`SupportedWithConstraints`, named prepared statements and session locks disabled while preserving transaction-scoped batch atomicity).

## Lossless Storage Compaction Growth, Tail-Latency, and Backup/Restore Parity Contracts (#1630)

- **Measured growth and latency APIs (`src/decapod/core/storage_compaction.rs`)**:
  - Exports `DATA_GROWTH_MEASUREMENT_SCHEMA_VERSION` (`"decapod.data-growth-measurement.v1"`), `STORAGE_COMPACTION_CODEC_VERSION` (`1`), `MeasurementFidelity` (`exact | sampled | estimated | unavailable`), `LatencyPercentilesUs`, `compute_latency_percentiles_us(samples_us)`, `GrowthRateMeasurement` (deterministic fixed-point `x100` bytes per operation/task/event and live bytes per operation), `ResourceObservation`, `DatastoreGrowthSnapshot`, `DataGrowthComparisonReport`, `measure_datastore_growth_snapshot(store_root, workload_label, task_count, operation_count)`, and `build_data_growth_comparison_report(...)`.
  - Pins exact `binary_version`, `storage_format_version` (`schemas::STORAGE_FORMAT_VERSION`), `codec_version`, `backend_scope = "local_sqlite"`, and `hosted_backend_status = "unavailable_local_only"`, preserves exact `MeasurementFidelity::Unavailable` markers for unmeasured host CPU/RSS counters and empty latency sample slices, and fails closed with `DATA_COMPACT_CLOUD_UNSUPPORTED` on Cloud repositories and `RELATIONAL_COMPACTION_UNSAFE` on any before/after logical event digest divergence.
- **Backup/restore parity verification (`src/decapod/core/storage_compaction.rs`)**:
  - Exports `BackupRestoreParityReport` and `verify_backup_restore_compaction_parity(source_store_root, restored_store_root)`, verifying read-only format compatibility, restored `PRAGMA integrity_check == "ok"`, zero `pragma_foreign_key_check` violations, byte-exact `logical_events_inventory` count and SHA-256 parity, exact `tasks` projection digest parity, identical `storage_components` / `storage_component_refs` inventories, and matching `storage.format_version`, `min_reader_version`, and `min_writer_version` metadata.

## Repository-Owned Memoria Store, Standalone CLI, Ambient Learning, Epistemic Authority & Outcome Attribution Contracts (#2622, #2623, #2624, #2625, #2626, #2627)

- **Repository-owned Memoria API (`src/decapod/plugins/memoria_bridge.rs`, schemas `decapod.memoria.repo-store.v2` & `decapod.knowledge-memoria-migration.v2`)**:
  - Exports `resolve_project_memoria_root`, `validate_confined_memoria_path`, `validate_no_ambient_personal_store`, `canonical_repo_identity`, `RepoMemoriaStore::{open_project, open, open_at, init_idempotent, is_authoritative_for_repo, materialize_state, rebuild_index, write_entry_authoritative, append_event_authoritative, revoke_entry_authoritative, get_entry, search_entries, load_for_resolve_context, set_require_standalone_cli}`, `MemoriaCliAdapter::{resolve_and_verify, run_json, status, query_by_label, query_by_text, sync_entries_to_memoria_ref, read_external_memoria_advisory_records}`, `reconcile_branches`, `detect_predecessors`, `migrate_from_predecessors`, `migrate_idempotent`, `shadow_read_compare`, `cutover_to_memoria`, `activate_fresh_repo_memoria`, and `rollback_to_legacy_sqlite`.
  - Fail-closed diagnostics: `MEMORIA_CHECKOUT_MISSING`, `MEMORIA_BARE_REPO_UNSUPPORTED`, `MEMORIA_PATH_ESCAPE_FORBIDDEN`, `MEMORIA_SYMLINK_FORBIDDEN`, `MEMORIA_NESTED_GIT_FORBIDDEN`, `AMBIENT_PERSONAL_STORE_FORBIDDEN`, `MEMORIA_FORK_ISOLATION_VIOLATION`, `MEMORIA_CLI_UNAVAILABLE`, `MEMORIA_CLI_UNTRUSTED_BINARY`, `MEMORIA_CLI_INCOMPATIBLE`, `MEMORIA_CLI_FAILED`, `MEMORIA_CLI_CORRUPT_OUTPUT`, `MEMORIA_STORE_CORRUPT`, `MEMORIA_PREDECESSOR_CORRUPT`, `MEMORIA_MIGRATION_DIVERGENT`, `SINGLE_WRITER_VIOLATION`, `VERSION_SKEW_DETECTED`, and `CUTOVER_BLOCKED_SHADOW_MISMATCH`.
- **Entrypoint preservation contract (`src/decapod/core/entrypoint_integrity.rs`, `src/decapod/core/assets.rs`, `src/decapod/core/scaffold.rs`)**:
  - Exports `USER_AUTHORED_START` (`"<!-- decapod-user-authored-start -->"`), `USER_AUTHORED_END` (`"<!-- decapod-user-authored-end -->"`), `split_managed_and_user_authored`, and `merge_managed_with_user_authored`.
  - `DECAPOD_GITIGNORE_RULES` ignores `.decapod/memoria/.local`, `.decapod/memoria/.local/*`, and `.decapod/memoria/*.lock` while keeping canonical `.decapod/memoria/` tracked.
- **Ambient learning, epistemic authority & outcome attribution contracts (`src/decapod/plugins/ambient_learning.rs`, `src/decapod/plugins/knowledge_outcome.rs`, `src/decapod/plugins/memoria_bridge.rs`)**:
  - Exports `EpistemicClass` (8 classes), `KnowledgeSemanticMeta`, `AmbientResolveRequest`, `AmbientKnowledgePacket`, `AmbientKnowledgeItem`, `ReconsiderationFlag`, `DependencyStatus`, `BoundedOmissionDiagnostic`, `resolve_ambient_knowledge`, `resolve_orientation_knowledge`, `evaluate_dependency_graph`, `DurableLessonCapture`, `capture_durable_lesson`, `BoundPromotionRequest`, and `admit_bound_promotion` (`decapod.ambient-learning.v2`).
  - Exports `KnowledgeStage` (7 stages), `ItemFeedbackPolarity`, `ItemStageObservation`, `record_item_stage_observation`, `load_item_stage_observations`, `summarize_item_attribution`, `ReplayArm`, `MatchedReplayRun`, `MatchedReplayReport`, and `evaluate_matched_replay` (`decapod.knowledge-outcome.v2`).
- **Executable proof suites (`tests/memoria_repo_store_2622_2623.rs`, `tests/memoria_git_portability_2624.rs`, `tests/knowledge_memoria_migration_2608.rs`, `tests/ambient_learning_e2e_2625.rs`, `tests/epistemic_history_conflict_2626.rs`, `tests/outcome_attribution_replay_2627.rs`)**:
  - Verifies real standalone `memoria` CLI (`memoria-ai`) interoperability with legacy SQLite `knowledge` table dropped, fail-closed CLI/store guards, full predecessor migration + crash-boundary restart + restricted-data isolation + rollback, Git portability + fresh offline clone index rebuild, two-agent divergent branch reconciliation, entrypoint user-edit preservation across repeated `init`/upgrade, cross-host A->B->C ambient continuity + dependency reconsideration + degraded modes, 8 epistemic classes + promotion firewall + 4 temporal axes + cycle-bounded dependency invalidation + pre-ranking auth/conflict under tiny budget & reversed insertion order, and 7-stage per-item attribution + matched-commit 3-arm replay.

## Cross-Host Governed Context Activation Reference Adapter & Matrix Contracts (#880)

- **Reference adapter & matrix API (`src/decapod/core/host_activation.rs`)**:
  - Exports `HOST_ACTIVATION_SCHEMA_VERSION` (`"decapod.host-activation.v1"`), `ACTIVATION_CONFORMANCE_RESULT_SCHEMA_VERSION` (`"1.0.0"`), `HostId` (`Codex`, `ClaudeCode`, `Antigravity`, `Custom`), `DiscoveryMode` (`InstructionDriven`, `RuntimeBound`, `Undiscovered`), `EnforcementBoundary` (`CooperativeHook`, `NativeMandatoryInterception`), `ObservationOrigin` (`LiveHostObserved`, `DeterministicFixture`, `NotRun`), `LifecycleBoundary`, `TruthSeekingObservation`, `EscalationObservation`, `ResumeContinuityObservation`, `ActivationTelemetry`, `HostActivationRun`, `ActivationVerdict`, `HostActivationEvaluation`, `evaluate_host_activation_run`, `AdversarialContextScenario`, `AdversarialContextVerdict`, `evaluate_adversarial_context_activation`, `HostActivationMatrixReport`, and `summarize_host_activation_matrix`.
  - Evaluates ordered Decapod lifecycle pressure points (`PromptEvaluation` -> `EntrypointDiscovery` -> `ContextBeforeMutation` -> `TaskAndWorkspaceCustody` -> `ChallengeInvestigationRevision` -> `EscalationAndAuthorityGate` -> `ProofBackedCompletion` -> `SessionResumeContinuity`) over existing CLI/RPC contracts without introducing a new agent runtime, pinpointing `first_ungoverned_boundary` whenever governance is missing, stale, or bypassed.

## Buildkite-vs-Native Full-Suite Validation Parity & CI-Only Selector Contracts (#779)

- **Parity & selector verifier API (`src/decapod/core/buildkite_native_parity.rs`)**:
  - Exports `BUILDKITE_NATIVE_PARITY_SCHEMA_VERSION` (`"decapod.buildkite-native-parity.v1"`), `ValidationProviderSelection` (`NativeFullSuite`, `BuildkitePreflight`), `resolve_validation_provider`, `ValidationParityObservation`, `ValidationParityVerdict` (`NativeFullSuiteProven`, `BuildkiteFullSuiteProven`, `ParityBlocked`), `ValidationParityReport`, and `evaluate_buildkite_native_parity`.
  - Resolves omitted or `false` `validation_buildkite_preflights` to `NativeFullSuite` (never disabling compile/test/CI proof) and explicit `true` to `BuildkitePreflight` using the same required-suite plan, same-workbranch candidate SHA, material digest, and current accepted target SHA.

## Exact Current-Branch Readiness Proof & Four-Question Admission Interfaces (#1052)

- **Core evaluator (`src/decapod/core/branch_readiness_proof.rs`)**:
  - Exports `BRANCH_READINESS_PROOF_SCHEMA_VERSION` (`"decapod.branch_readiness_proof.v1"`), `EnforcementScope` (`LocalMediatedOnly | RemoteForgeProtected`), `ModelAssessmentPolicy` (`Disabled | Optional | RequiredByAcceptedPolicy`), `ModelAssessmentStatus`, `RequiredCheckRecord`, `ModelAssessmentRecord`, `BranchReadinessSubject`, `BranchReadinessDisposition` (`Ready | Stale | Blocked | Unsupported`), `BranchReadinessReason`, `HistoricalObservation`, `FourQuestionReadinessSummary`, `SourceBoundPublicStatusExport`, `BranchReadinessVerdict`, and `evaluate_branch_readiness_proof`.
  - Produces a read-only `FourQuestionReadinessSummary` (task, intent, actor/custody generation, verified evidence IDs, preserved historical observations, disposition, and effective model-assessment status) alongside a minimum `SourceBoundPublicStatusExport` bound to exact candidate head, accepted base, and policy epoch without inventing a second proof engine.

## Container-Custody Proof Verifier for Supabase & Gatekeeper Regressions (#1379)

- **Container-custody proof API (`src/decapod/core/container_custody_proof.rs`)**:
  - Exports `CONTAINER_CUSTODY_PROOF_SCHEMA_VERSION` (`"decapod.container-custody-proof.v1"`), `CustodyRegressionSuite` (`DefaultSuite`, `SupabasePreview`, `GatekeeperScanner`, `ParallelStorage`), `required_custody_regression_suites()`, `CustodyGateDisposition` (`Passed`, `Failed`, `Skipped`, `Unavailable`), `ContainerExecutionIdentity`, `CustodySuiteResult`, `ContainerCustodyObservation`, `ContainerCustodyVerdict`, `ContainerCustodyReport`, and `evaluate_container_custody_proof`.
  - Distinguishes `ContainerCustodyProven` from `HostScopedOnlyNotContainerCustody` and `CustodyProofFailedOrIncomplete`, preserving ordinary-host test results within host scope without ever letting host-only receipts claim container custody.

## Authenticated Claude Code Activation Pilot Protocol & Compact Evidence Contracts (#1888)

- **Pilot verification API (`src/decapod/core/claude_code_pilot.rs`)**:
  - Exports `CLAUDE_CODE_PILOT_SCHEMA_VERSION` (`"decapod.claude-code-pilot.v1"`), `ClaudeCodePilotPins`, `PilotBoundary`, `PilotResourceMetrics`, `ClaudeCodePilotRun`, `ClaudeCodePilotVerdict` (`VerifiedGovernedCompletion`, `DeferredPreInference`, `IncompleteOrUngoverned`), `ClaudeCodePilotReport`, and `evaluate_claude_code_pilot`.
  - Links compact redacted pilot evidence back to `#880`, `#1095`, and `#1888` while keeping `functional_correctness_passed`, `reported_context_observed`, and `independently_verified_governed_completion` strictly separated and unavailable resource metrics as `None`.

## Derived Release Candidate Four-Platform Archive Parity Interfaces (#1399)

- **Core evaluator (`src/decapod/core/derived_release_archive_parity.rs`)**:
  - Exports `DERIVED_RELEASE_ARCHIVE_PARITY_SCHEMA_VERSION` (`"decapod.derived_release_archive_parity.v1"`), `REQUIRED_DERIVED_PLATFORM_TARGETS` (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `x86_64-apple-darwin`, `aarch64-apple-darwin`), `DerivedPlanKind`, `DerivedReleaseManifestSnapshot`, `DerivedArchiveArtifact`, `DerivedReleaseSideEffectLedger`, `DerivedReleaseCandidateSubject`, `DerivedReleaseParityReason`, `DerivedReleaseParityVerdict`, and `evaluate_derived_release_archive_parity`.
  - Complements `core::derived_release_profile` and `core::derived_release_driver` by validating PR/tag plan parity, non-skipped execution across all four native platform archives, SHA-256 checksum sidecar equality, optional executable version probes, toolchain pinning, semver compatibility, and zero-publish dry-run isolation.

## Dactyl Pilot Fresh Cloud Sign-In, Session Custody Reuse & Mixed-Worktree Routing Contracts (#1859)

- **Pilot verification API (`src/decapod/core/dactyl_pilot_routing.rs`)**:
  - Exports `DACTYL_PILOT_ROUTING_SCHEMA_VERSION` (`"decapod.dactyl-pilot-routing.v1"`), `WorktreeBackendRoute` (`Local`, `Cloud`), `contains_pilot_sensitive_material`, `sha256_file_if_present`, `MixedWorktreeRoutingObservation`, `DactylPilotObservation`, `DactylPilotVerdict`, `DactylPilotReport`, and `evaluate_dactyl_pilot_routing`.
  - Records the exact installed released CLI version, verifies fresh GitHub sign-in initiation and resumption with a server-authorized Dactyl project, verifies subsequent-process scoped custody reuse, verifies explicit Cloud denial without mutating canonical local SQLite bytes, and validates `#1777` mixed-worktree backend routing.

## Admin-Approved Non-Interactive Cloud Authentication via SSH Challenge-Response & Seat-Scoped Session Tokens (#2497)

- **CLI surfaces (`src/decapod/cli.rs::CloudCommand::Login`, `src/decapod/lib.rs::run_cloud_command`)**:
  - `decapod cloud login --non-interactive [--ssh-key <PATH>] [--seat-token-stdin] [--format text|json]`:
    - `--non-interactive`: Authenticates a headless or container cloud workspace without opening a browser or waiting for an interactive login page. Resolves the SSH private key (`--ssh-key`, `DECAPOD_CLOUD_SSH_KEY`, or standard `~/.ssh/id_ed25519` / `~/.ssh/id_ecdsa` / `~/.ssh/id_rsa`) and drives the challenge-response exchange against the configured Cloud origin when administrator non-interactive approval is active; fails closed with structured `NonInteractiveAuthDiagnostic` JSON (`approval_required`, `revoked`, `scope_denied`, `expired`, `challenge_invalid`, `transient_transport_failure`) without creating local SQLite state.
    - `--seat-token-stdin`: Reads a bounded UTF-8 JSON `SeatSessionGrant` payload (`<= 16384` bytes) from stdin, verifies administrator `approval_id`, expiration, and repository scope, persists it into private outside-repository mode-`0600` local custody, zeroizes the input buffer, and prints only a secret-free `SeatSessionSummary` (`session_id`, `organization_id`, `seat_id`, `principal_id`, `approval_id`, `ssh_key_fingerprint`, `allowed_repositories`, `expires_at_epoch`, `remaining_seconds`, `refresh_count`, `revoked`).
  - `decapod cloud status [--format text|json]`: Includes read-only `seat_session` (`Option<SeatSessionSummary>`) in JSON and text output via `core::cloud_ssh_auth::inspect_seat_session_readonly` with zero filesystem writes and zero token material exposed.
  - `decapod cloud logout` / `decapod cloud revoke`: Purges the local seat-scoped session file alongside standard device custody (`SeatSessionStore::delete`) so revoked/logged-out sessions cannot be silently reused.
- **Core Rust API (`src/decapod/core/cloud_ssh_auth.rs`)**:
  - Exposes `AdminNonInteractiveApproval`, `validate_admin_approval`, `SshChallenge`, `SshChallengeRequest`, `SshChallengeResponse`, `sign_ssh_challenge_with_keygen`, `verify_ssh_challenge_signature`, `ssh_public_key_fingerprint`, `ChallengeReplayGuard`, `SeatSessionGrant`, `SeatSessionRecord`, `SeatSessionSummary`, `SeatSessionStore`, `NonInteractiveAuthTransport`, `authenticate_noninteractive_with_transport`, `revoke_noninteractive_session_with_transport`, `inspect_seat_session_readonly`, `ingest_approved_seat_token_from_stdin`, `ingest_approved_seat_token_json`, `resolve_default_ssh_key_path`, and `NonInteractiveAuthDiagnostic`.
  - Default interactive `decapod cloud login` browser/device-code flow remains untouched when none of `--non-interactive`, `--ssh-key`, or `--seat-token-stdin` are supplied.

## Enterprise Auth & Read-Only Effective Config CLI, RPC, and Docs Contracts (#2483)

- **CLI surfaces (`src/decapod/cli.rs::AuthCli`, `AuthCommand`, `ConfigCli`, `ConfigCommand`, `src/decapod/lib.rs::run_auth_command`, `run_config_command`)**:
  - `decapod auth status [--format text|json] [--json]`: Read-only zero-write session and custody inspection returning `decapod.auth-session.v1` with zero plaintext tokens and zero network egress.
  - `decapod auth whoami [--format text|json] [--json]`: Read-only zero-write principal identity returning `decapod.principal.v1` (`human | non_human_agent | workload`, subject ID, delegating human, role, org/repo scopes, `aal1 | aal2`, expiration, revocation epoch, DPoP thumbprint); fails closed on expired, revoked, or scope-mismatched credentials.
  - `decapod auth login [--idp <provider>] [--mode device|pkce|workload] ...`: Authenticates human workforce sessions (OIDC/SAML PKCE or device flow) or short-lived non-human agent/workload sessions (OIDC/SPIFFE/X.509 + Ed25519 DPoP) with stdin assertion support (`--assertion-stdin`) and strict static-key refusal (`AUTH_STATIC_KEY_FORBIDDEN`).
  - `decapod auth step-up [--method webauthn|fido2|totp|hardware_key|passkey] [--challenge-id <id>] [--ttl-seconds <n>] [--assertion-stdin]`: Elevates an active session to `aal2` for a bounded window without echoing assertions.
  - `decapod auth verify-revocation [--principal-epoch <n>] [--delegator-epoch <n>] [--revoked-subject <id>] [--epoch-file <path>] [--offline]`: Fail-closed verification against principal and delegating-human/SCIM revocation epochs, immediately deleting local custody on expiry or revocation.
  - `decapod auth logout [--keep-device-key]`: Immediately invalidates local enterprise session custody and bound device key (idempotent).
  - `decapod config effective [--format text|json] [--json] [--offline] [--remote-snapshot <path>]`: Strictly read-only zero-write merged runtime policy envelope (`decapod.effective-config.v1`). No org, billing, or IdP mutation subcommands exist under `decapod config`.
- **Read-only session-free RPCs (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**:
  - Registers `auth.status`, `auth.whoami`, and `config.effective` (`read_only: true`, `session_required: false`) in `OP_META` / `RPC_OPS`, `static_capabilities()`, `is_read_only_rpc_op()`, `rpc_op_bypasses_session()`, and zero-write early RPC dispatch.
- **Documentation & tests (`src/decapod/core/docs_cli.rs`, `docs/agent/command-contracts.md`, `tests/enterprise_auth_effective_config_2483.rs`)**:
  - Synchronizes `docs/agent/command-contracts.md` via source-built `decapod docs build` and verifies positive flows plus negative controls across CLI, RPC, interop manifest, and library boundaries.

## Historical source and work-claim observations

The read-side capability matrix and logical contract both list the existing
`observe.evidence_ref` operation. The nested `decapod.observe-source-provenance.v2` object exposes
`coverage.decisions` independently of `pagination.has_more`. The scan reads at
most 256 rows plus one lookahead. Consumers must restart a changed observation
and cannot extend the scan by paging links. `applicability.receipt` records
status, candidate, integrity, trajectory comparison and historical outcome.
Its optional `scope` is `project_prerequisites` only for a matching scoped
trajectory and epoch. A legacy outcome with absent scope cannot establish
what ran. Only a matching candidate, bound run and known scope can supply
`historical_proof_passed`, which refers to that scope alone. No source
trace proves line authorship or current readiness. The source path is literal.
Brackets, question marks and asterisks are ordinary filename characters. Selectors
with surrounding whitespace are rejected to avoid silently selecting another file.
Incomplete Git history output is reported as a coverage gap.

For `todo work-claim --id <id> --format json`, a typical additive fragment is
`{"attempt":1,"attempt_known":false,"lease_generation":2,"lease_lifecycle":"extended"}`.
An absent generation is unknown. A recorded generation alone does not imply an
active lease. When local custody records persist an expired or released
lease, the CLI reports that terminal state even after clearing the owner and
deadline. A missing deadline alone does not identify which transition occurred.
An omitted trajectory can indicate a different store, a
missing cookie or a different task. The legacy attempt is a compatibility placeholder. A task-only
read has `dependency_readiness.state=unobserved` and `validation_status=unknown`. Both completed and done need
applicable proof. Unknown task states stay unknown.
`verification_details` carries the task revision binding and up to 32 ordered
rows, each with bounded identifiers, optional SHA-256 input digest, output
digest, nullable recorded outcome and conflict marker. Missing run IDs denote
recorded rows with unknown execution count. Existing verification producers
can omit both run and input. Malformed counts and truncation limit coverage.
This detail object excludes command lines and raw fixture inputs.

## Bounded MCP tool schemas (#2033)

`mcp serve --tool-list-bytes` caps successful `tools/list` JSON-RPC payloads.
Hosts can opt into exact-name retrieval using
`_meta["decapodlabs.ai/toolNames"]`. Filtered results report the versioned
registry digest. Empty, repeated, or unknown names and stale cursors produce
`-32602`. Tool execution still checks session and custody separately.

## Admitted Observation Publication CLI, RPC, Configuration, and Recovery Contracts (#2405)

- **CLI surface (`src/decapod/cli.rs::CloudCommand::Projection`, `CloudProjectionCommand`, `src/decapod/lib.rs::run_cloud_projection_command`)**:
  - `decapod cloud projection publish [--stdin | --file <path> | --rev <ref>] [--no-verify-readback] [--dry-run] [--format json|text]`: Validates a bounded composable observation bundle (`darkmatter.structural_projection.bundle.v1`, `<= 262,144` bytes per unit, canonical `overview` -> optional `delta` -> sorted `component` ordering, exact 40-hex Git `commit_sha`/`tree_sha`/`predecessor_sha`, and SHA-256 `content_digest` parity), publishes units sequentially over Dactyl authenticated control transport, optionally verifies independent readback, and persists a machine-local durability receipt. Refuses Local-backend repositories with `OBSERVATION_LOCAL_BACKEND_DENIED` and zero network egress.
  - `decapod cloud projection status [--format json|text]`: Read-only status reporting effective backend, `[repo.observation_publication]` configuration, durable obligation counts (`required`, `in_flight`, `verified`, `unknown`, `failed`, `recovered`), and pending/last-verified receipts without network side effects.
  - `decapod cloud projection recover [--rev <ref>] [--limit <n>] [--no-verify-readback] [--format json|text]`: Replays pending/interrupted/unknown obligations from a fresh process by invoking the configured read-only producer command or reconciling `unknown` outcomes via independent persisted readback.
  - `decapod cloud projection readback [--rev <ref>] [--unit-kind <kind>] [--unit-key <key>] [--limit <n>] [--format json|text]`: Queries independent persisted observation readback over the Dactyl control transport without mutating hosted state; degrades explicitly when the backend has not yet allowlisted readback on the device control seam.
- **RPC & capability discovery (`src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**: Registers `cloud.projection.publish`, `cloud.projection.status` (`read_only: true`), `cloud.projection.recover`, and `cloud.projection.readback` (`read_only: true`) in `OP_META`, `static_capabilities()`, `is_read_only_rpc_op()`, and the Cloud-backend RPC allowlist, and documents the surface in embedded agent docs (`src/decapod/core/docs_cli.rs`).
- **Configuration contract (`src/decapod/cli.rs::RepoContext::observation_publication`, `src/decapod/core/cloud_observation.rs::ObservationPublicationConfig`)**: Adds opt-in `[repo.observation_publication]` (`enabled`, `schema_version`, `coverage_scope`, `producer_command`, `producer_timeout_seconds`, `max_unit_bytes`, `verify_readback`). Disabled by default so Local and unconfigured repositories incur zero egress and unchanged behavior.
- **Verification suite (`tests/cloud_observation_2405.rs`)**: Exercises positive single/multi-revision publication, idempotent replay, post-commit `unknown` readback reconciliation, fault-injected denials/outages/tampered readbacks/invalid bundle invariants, workspace retirement recoverability guard, fresh-process producer recovery, and Local zero-egress enforcement.

## Deterministic Verification Lane CLI, RPC, Pilot Adapter, and Common Typed Evidence Contracts (#2380, #2381, #2382)

- **CLI surface (`src/decapod/plugins/verify.rs::VerifyCommand::Lane`, `VerifyLaneCli`, `VerifyLaneCommand`, `run_verify_lane_cli`)**:
  - `decapod qa verify lane capabilities [--config <json>] [--platform <os-arch>] [--json]`: Read-only offline discovery (`is_read_only_lane_lookup`) reporting pinned Anneal and Tear descriptors with live `ProviderLiveProbeSummary` facts from `anneal_pilot::discover_anneal_capability` and `tear_pilot::discover_tear_capability`, zero network/install, and zero DB creation on unconfigured repos.
  - `decapod qa verify lane run --obligation <json> [--config <json>] [--observation <json>] [--provider-input <json>] [--no-persist] [--json]`: Adjudicates and persists canonical `VerificationEvidenceRecord` into `.decapod/data/decapod.db` (`events::VERIFICATION`). Accepts `ProviderRunInput::TearCustody` (executing `tear_pilot::run_custody_exploration`) or `ProviderRunInput::AnnealReceiptV3` (parsing/evaluating via `anneal_pilot::parse_anneal_receipt_v3` + `evaluate_anneal_receipt_evidence`) in addition to trusted runner observations.
  - `decapod qa verify lane inspect [--evidence-id <id>] [--obligation-id <id>] [--provider anneal|tear] [--commit-sha <sha>] [--limit <n>] [--context <json>] [--json]`: Inspects persisted records, verifies `record_digest`, and evaluates unified dependency-invalidation applicability (`evaluate_verification_applicability`).
  - `decapod qa verify lane replay --evidence-id <id> [--observation <json>] [--context <json>] [--json]`: Deterministically replays persisted evidence—automatically executing `tear_pilot::replay_from_token` inside a fresh isolated disposable SQLite store for persisted `tpbt1_decapod_` Tear counterexamples—while preserving `reproducibility_distinct_from_correctness: true` and `grants_validation_or_release_readiness: false`.
- **RPC & interop surface (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**: Registers `verify.lane.capabilities` (`read_only: true`), `verify.lane.run` (`read_only: false`), `verify.lane.inspect` (`read_only: true`), and `verify.lane.replay` (`read_only: true`) in `interop::OP_META` / `RPC_OPS`, `rpc::static_capabilities()`, `rpc::is_read_only_rpc_op()`, and `lib.rs` `rpc_handlers::handle_verify_lane_*` with typed parameter structs (`VerifyLaneCapabilitiesParams`, `VerifyLaneRunParams` carrying optional `provider_input: Option<ProviderRunInput>`, `VerifyLaneInspectParams`, `VerifyLaneReplayParams`).
- **Common typed evidence & pilot Rust APIs (`src/decapod/core/deterministic_verification.rs`, `src/decapod/core/anneal_pilot.rs`, `src/decapod/core/tear_pilot.rs`)**:
  - Core lane & bridges: `VERIFICATION_LANE_SCHEMA` (`"decapod.verification-lane.v1"`), `ProviderLiveProbeSummary`, `ProviderRunInput`, `bridge_anneal_evidence_envelope`, `bridge_tear_exploration_result`, `bridge_formal_obligation_verdict`, `discover_verification_providers`, `evaluate_verification_run`, `run_verification_obligation`, `run_verification_obligation_with_provider`, `inspect_verification_evidence`, `replay_verification_evidence`, `evaluate_verification_applicability`, `consume_verification_evidence_for_obligation`, `compute_verification_runner_attestation`, `compute_replay_digest`, and `compute_evidence_record_digest`.
  - Anneal pilot (`#2381`): `ANNEAL_PROPERTY_SPEC_SCHEMA`, `ANNEAL_EVIDENCE_ENVELOPE_SCHEMA`, `ANNEAL_QUALIFICATION_REPORT_SCHEMA`, `pinned_anneal_metadata`, `inventory_pure_scalar_predicates`, `pilot_capacity_conservation_spec`, `verify_pilot_subject_rust_conformance`, `parse_anneal_receipt_v3`, `evaluate_anneal_receipt_evidence`, `discover_anneal_capability`, `invoke_pinned_anneal`, `run_synthetic_qualification_corpus`, and `build_qualification_assessment`.
  - Tear pilot (`#2382`): `TEAR_PILOT_SCHEMA`, `TEAR_PILOT_TOKEN_PREFIX` (`"tpbt1_decapod_"`), `TearDeterminismBoundary`, `TearExplorationConfig`, `TearReplayToken::{build, decode}`, `compute_custody_model_digest`, `discover_tear_capability`, `parse_tear_cli_output`, `evaluate_result_freshness`, `run_custody_exploration`, and `replay_from_token`.
- **Verification suites (`tests/unit/core/proof_tests.rs`, `tests/unit/plugins/verify_tests.rs`, `tests/concurrency_state_machine_2174.rs`)**: Proves all 6 Anneal/Tear bridge mappings, side-by-side SQLite non-conflation, live Tear counterexample persist -> inspect -> `tpbt1_decapod_` replay, unified commit/tree/spec/model/toolchain drift invalidation, 7-case Anneal qualification, `#2382` Tear positive/negative/adverse controls, and unconfigured repo orthogonality in existing cataloged test targets.

## Zero-Write Read-Only Observability RPC & Snapshot Storage Contracts (#2247)

- **Process, stdin, HTTP, and library RPC surfaces (`src/decapod/lib.rs`)**:
  - Preserves the exact `RpcResponse` JSON envelope, CLI parity with `decapod observe <subcommand>`, and fail-closed refusals (cross-scope `CROSS_SCOPE_DENIED`, untrusted branch policy, and invalid/unsupported `[repo].backend` config) across all 8 operations in `ALLOWLISTED_OBSERVE_RPC_OPS` while guaranteeing zero filesystem creation or modification on cold, warm, and active-WAL Local repositories.
- **Internal storage primitives (`src/decapod/core/storage_lock.rs`, `src/decapod/core/db.rs`)**:
  - Exports `StorageLock::acquire_existing_shared_readonly(db_path, timeout) -> Result<Option<StorageLock>, DecapodError>` and `db::{ReadonlySnapshotConnection, db_connect_readonly_snapshot_bounded}` for physically zero-write read-only queries over live WAL SQLite datastores through the Dactyl `AccessMode::ReadOnly` seam.
- **Integration verification (`tests/observability_projections.rs`)**:
  - `issue_2247_readonly_observe_rpc_cold_warm_active_wal_and_fail_closed_zero_writes` asserts byte-identity across all non-Git files (including `decapod.db`, `decapod.db-wal`, `decapod.db-shm` offset 104, `migrations/catalog.json`, `version_counter.json`, and absence of `decapod.db.lock` / `traces.jsonl`) across cold checkouts (`--op` and `--stdin`), warm checkouts (`--op`, `--stdin`, `execute_library_rpc`, and CLI parity), active uncheckpointed WAL writers (confirming live WAL event visibility), and fail-closed cross-scope and unsupported-backend refusals.

## Managed Spec Projection Reconciliation CLI & RPC Contracts (#2108)

- **CLI (`src/decapod/cli.rs::WorkspaceCommand::Reconcile`, `src/decapod/lib.rs`)**: Adds `decapod workspace reconcile [--dry-run] [--apply [--commit [--checkpoint-id <ID>]]] [--base-branch <BASE>] [--json]`. Defaults to read-only `--dry-run` preview unless `--apply` is specified (`--dry-run` overrides `--apply`). Emits structured `WorkspaceReconciliationReport::Preview` (`status`: `up_to_date | clean | recoverable_projection_only | manual_resolution_required`, immutable `head_commit`, `base_commit`, `merge_base`, per-path `MergeConflictFamily`, `recoverable_paths`, `blocking_paths`, `mutated: false`) or `WorkspaceReconciliationReport::Applied` (`completed_steps`, `recovered_spec_paths`, `refreshed_manifest`, `governance_reconciled`, `merge_committed`, `checkpoint_id`, `spec_review`, and `next_required_steps`).
- **RPC & capabilities (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**: Registers `workspace.reconcile` (`session_required = true`, `read_only = false`, worktree-gated via `enforce_worktree_requirement_for_rpc_in_dir`, dispatched to `rpc_handlers::handle_workspace_reconcile`) in `RPC_OPS`, `static_capabilities()`, and `is_workspace_file_operation`.
- **Merge preflight diagnostics (`src/decapod/core/workspace.rs::check_merge_conflicts_for_branch`, `src/decapod/core/workspace_reconcile.rs::format_preflight_conflict_error`)**: Emits exact immutable `head` and `base` commit SHAs alongside typed conflict lines (`managed_spec_projection`, `authored_spec_review`, `managed_spec_manifest`, `governance_lineage`, `reviewed_configuration`, `source_conflict`, `manual_review`) and surfaces `decapod workspace reconcile --apply` when all conflicts are projection-only.
- **Verification (`tests/unit/core/workspace_tests.rs`, `tests/merged_governance_journal_1780.rs`)**: Covers all six conflict families, zero object/index/worktree mutation (including linked worktrees with spaces), disjoint vs overlapping 3-way managed spec merge, two-workstream accepted-merge recovery with `verify-checkpoints` proof and `STALE_SPEC_REVIEW` surfacing, refusal without mutation on authored spec overlap and `.decapod/config.toml` conflicts, and concurrent accepted-base advance detection.

## Hosted Lease Renewal & Heartbeat Preflight Contract (#2336)

- **CLI & Rust dispatch contract (`src/decapod/core/todo.rs`, `src/decapod/core/cloud_workspace.rs`)**: `decapod todo renew --id <id> [--agent <actor>] [--lease-seconds <60..=86400>] [--heartbeat]` under `[repo].backend = "cloud"` dispatches through `dispatch_cloud_renew` before `CloudTodoStoreFactory::build`, validating actor identity and TTL (`validate_cloud_renew_inputs`) and checking `CloudCustodyStore::has_custody_candidate` before `DactylProofControlTransport::from_context`.
- **Fail-closed error contract**: Unbound or mismatched checkouts return `DecapodError::ValidationError("CLOUD_CUSTODY_UNBOUND: ...")` deterministically without external transport, online authentication, hosted task-store construction, or `.decapod/data/decapod.db` creation; compatible local custody bindings continue to require live Cloud authentication, exact routed `project_id` lookup, and fencing-generation verification.
- **Verification (`tests/cloud_cli_boundary.rs`)**: `production_cli_dispatch_uses_remote_store_and_never_local_sqlite` and `hosted_renewal_preflight_rejects_mismatched_binding_and_preserves_auth_for_bound_candidate` cover unbound `renew` and `renew --heartbeat`, mismatched actor/repository bindings, zero `CloudTodoStoreFactory::build` calls, zero SQLite initialization, and live Cloud auth progression for compatible local custody records.

## Sender-Bound Cloud Consent CLI & Wire Contracts (#2322)

- **CLI subcommands (`src/decapod/plugins/policy.rs::PolicyCommand`)**:
  - `decapod govern policy request [--transition-id <64-hex>] [--scope <scope>] [--request-id|--operation-id <uuid>] [--rationale <text>] [--consequences <text>] [--expires-in-seconds <60..=86400>] [--format text|json]`: on Cloud repositories emits `CloudConsentRequestResult` (`schema = "decapod.cloud-consent-request.v1"`) with `status` (`pending | authorized | denied | expired | superseded | uncertain`), `request_id`, `operation_id`, `consent_url` (validated bounded `https://` link when confirmed), `reused_existing`, `grant_carried: false`, `reconcilable: true`, and agent-only `next_action` (zero human CLI commands); on Local repositories fails closed with `CLOUD_CONSENT_BACKEND_REQUIRED` (no local WebAuthn ceremony; `#2294`/`#1949`).
  - `decapod govern policy poll --request-id|--operation-id <uuid> [--transition-id <64-hex>] [--scope <scope>] [--format text|json]`: emits `CloudConsentPollResult` (`schema = "decapod.cloud-consent-poll.v1"`) with `status`, `live_valid`, `decision_id`, `authority_basis`, `human_decision_maker`, `denial_reason`, `decided_at`, `grant_carried: false`, and agent-only `next_action`.
  - `decapod govern policy consume --cloud-request-id|--operation-id <uuid> [--transition-id <64-hex>] [--scope <scope>] [--format text|json]`: polls through the authenticated requesting scope, independently validates live provider authority, expiry, and exact candidate binding, fails closed with typed diagnostics (`CLOUD_CONSENT_PENDING`, `CLOUD_CONSENT_DENIED`, `CLOUD_CONSENT_EXPIRED`, `CLOUD_CONSENT_SUPERSEDED`, `CLOUD_CONSENT_UNCERTAIN`, `CLOUD_CONSENT_AUTHORITY_INVALID`, `CLOUD_CONSENT_BINDING_MISMATCH`, `CLOUD_CONSENT_REQUEST_NOT_FOUND`), and emits `ConsumedTransitionReceipt` on confirmed live authorization without writing local SQLite on Cloud-backend repositories.
- **Wire RPC contract (`src/decapod/core/repository_policy_approval.rs::cloud`)**:
  - Targets `propodus_governance_agent_v1` over DPoP `/functions/v1/decapod-onboarding/cloud-control` with actions `request_exception` (`OperationKind::Write`), `poll_request` (`OperationKind::Read`), `resolve_live_decision` (`OperationKind::Read`), and `verify_decision` (`OperationKind::Read`), preserving `propodus_governance_v1` for legacy bearer JWT verification.

## Cloud MFA Browser Handoff, Masked Terminal Entry, and Sanitized Diagnostics (#2042)

- **Core MFA API (`src/decapod/core/cloud_mfa.rs`)**: Exports `CLOUD_MFA_SETUP_URL`, `mfa_handoff_url(repo_slug)`, `validate_mfa_handoff_url(raw)`, `is_sensitive_mfa_key(key)`, `redact_mfa_text(raw)`, `omit_sensitive_mfa_json(value)`, `contains_sensitive_mfa_or_token_material(text)`, `sanitize_diagnostic(diagnostic)`, `MfaCode`, `MaskedCodeInput`, `read_masked_totp_code`, `read_masked_totp_code_tty`, `MfaAccountState`, `MfaChallenge`, `MfaVerifyError`, `MfaReconcileState`, `MfaStepUpOutcome`, `MfaStepUpTransport`, and `run_interactive_mfa_step_up`.
- **Diagnostic & CLI contracts (`src/decapod/core/error.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_admin.rs`, `src/decapod/core/todo.rs`, `src/decapod/lib.rs`)**:
  - `CloudAuthDiagnostic::sanitized` and `DecapodError::Display` enforce zero emission of `otpauth://`, base32 setup keys, QR payloads, one-time codes, JWTs, bearer/DPoP tokens, and refresh tokens in terminal output, error messages, and JSON diagnostics (`print_cloud_auth_json_if_needed`).
  - `diagnostic_for_status_code("mfa_step_up_required", repo_slug)` and `admin_transport_error_with_metadata` emit `status = "mfa_required"`, `error_code = "mfa_step_up_required"`, and validated first-party `authorization_url` (`https://decapodlabs.ai/signup/?step=mfa[&repo=...]`).
  - `cloud_todo_diagnostic_with_auth` preserves validated `authorization_url` for `CloudAuthStatus::MfaRequired` alongside `operation_id` so agent-triggered `decapod todo add` resumes cleanly via `decapod cloud login --format json` and `--operation-id`.
- **Regression coverage (`src/decapod/core/cloud_mfa.rs`, `tests/cloud_dpop_e2e_1878.rs`, `tests/cloud_admin_boundary.rs`)**: Exercises first-time browser handoff without secret leakage, masked 6-digit code entry with backspace, kept-open prompt on rejected/expired codes with fresh challenge on explicit `'r'` retry, ambiguous verification reconciliation before replay (verified, still-required, and fail-closed `OutcomeUnknown`), and end-to-end `decapod cloud login`, `decapod todo add --operation-id`, and `decapod cloud members assign` resumption with repository-scoped access and zero local SQLite creation.

## Dactyl v0.26.0 Portable `#166`/`#168` Diagnostic and Consumer Qualification Contract (`#2277` Phase 3)

- **Portable `CloudAuthErrorCode` & RPC failure classification (`src/decapod/core/error.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**:
  - Exposes 12 machine-readable `snake_case` codes across `CloudAuthDiagnostic.error_code` and RPC error envelopes: `capability_unsupported` (`unsupported_no_recovery`), `stale_cursor` / `cursor_expired` / `cursor_version_mismatch` / `snapshot_changed` / `snapshot_stale` / `generation_mismatch` / `reference_expired` (`stale_state_reread_required`), `cursor_scope_mismatch` / `reference_redacted` (`authority_required`), `reference_not_found` (`invalid_input`), and `reference_digest_mismatch` (`failed_proof_repair_required`). Every refusal sets `retry_safe = false` and forbids raw SQL/HTTP workaround advice.
- **Consumer qualification test suite (`tests/dactyl_consumer_qualification_166_168.rs`)**:
  - Exercises compiled `decapod` CLI/RPC dispatch (`todo add/get`, `data federation add/link/get/graph`, `observe supervisory`, `rpc --op observe.supervisory`, `rpc --op observe.timeline`, `rpc --op store.query`) inside governed isolated worktrees alongside concurrent `DactylBridge::open_local(..., AccessMode::ReadOnly)::atomic()` snapshot coherence, independent per-stream sequence numbers (`todo` vs `federation` in canonical `events`), bounded pagination, missing/unknown ref refusals, all 12 portable `#166`/`#168` transport error classifications, and explicit separation of verified Local consumer execution vs pending live hosted Cloud round-trips.

## Cooperative Deadline Storage Scans & Truthful Single-Candidate GC Budget Reporting (#2281)

- **Workspace storage deadline APIs (`src/decapod/core/workspace_storage.rs`, `src/decapod/core/workspace.rs`)**: Exposes `pub fn measure_directory_bytes_until(root: &Path, deadline: Option<Instant>) -> Option<DirectoryByteUsage>`, `pub fn measure_directory_bytes_with_seen_until(root: &Path, seen_inodes: &mut HashSet<(u64, u64)>, deadline: Option<Instant>) -> Option<DirectoryByteUsage>`, `pub fn git_tracked_files_until(checkout_root: &Path, deadline: Option<Instant>) -> Option<HashSet<PathBuf>>`, `pub fn find_ignored_nonreproducible_assets_until(checkout_root: &Path, deadline: Option<Instant>) -> Option<Vec<IgnoredAssetFinding>>`, and `pub(crate) fn workspace::worktree_is_dirty_with_timeout(path: &Path, timeout: Duration) -> Result<bool, DecapodError>` while keeping existing unbounded wrappers (`measure_directory_bytes`, `measure_directory_bytes_with_seen`, `git_tracked_files`, `find_ignored_nonreproducible_assets`, `worktree_is_dirty`) intact.
- **`GcReport` budget accounting contract (`src/decapod/core/workspace_gc.rs`)**: Preserves the existing `GcOptions` and `GcReport` JSON/Rust schemas (`budget_exhausted`, `evaluated_candidates`, `remaining_candidates`, `elapsed_ms`, `physical_bytes_reclaimed`, `apparent_bytes_reclaimed`, `reclaimed`, `would_reclaim`, `skipped`, `legacy_plan`) and guarantees that an over-budget candidate during planning (including a single candidate) sets `budget_exhausted = true`, keeps `remaining_candidates >= 1`, omits partial byte totals and incomplete classifications, and preserves disk and ledger state for subsequent retry.
- **Regression coverage (`src/decapod/core/workspace_storage.rs`, `tests/workspace_gc_storage_2034_2035.rs`)**: `cooperative_directory_byte_scan_defers_without_partial_totals_after_deadline`, `final_slow_clone_is_preserved_and_can_retry_after_budget_expiry`, and `expired_budget_defers_single_scratch_candidate_and_recovers_on_retry` verify expired-deadline deferral, truthful accounting, inherited-tag batched ref verification, unique-ref preservation on retry, and final receipt-backed reclamation.

## Structured JSON Timeout Contract for `govern project-check` and Local `validate` (#2116)

- **CLI `--format json` timeout/contention output (`src/decapod/lib.rs::emit_validation_timeout_json_if_applicable`)**:
  - When `decapod govern project-check [--refresh-specs] --format json` or local `decapod validate --format json` terminates with `VALIDATE_TIMEOUT_OR_LOCK` (worker timeout or storage lock contention), stdout emits a complete structured JSON document instead of empty output:
    - `status: "fail"`, `scope`, `delivery_tier`, `forge`, `publication_ready: false`, `git_published: false`, `forge_admitted: false`
    - `error_code: "VALIDATE_TIMEOUT_OR_LOCK"`, `reason_code` (`"timeout_running_validations"` | `"timeout_acquiring_lock"`), `error`, `timeout_secs`
    - `active_gate` (`Option<String>`), `active_gate_state` (`Option<String>`), `active_gate_elapsed_ms` (`Option<u64>`)
    - `self_heal`: array of all completed pre-worker heal actions (e.g., `heal_override_checksum`, `heal_release_bound_entrypoints`, `heal_generated_dockerfile`) merged with completed in-worker refresh actions (`refresh_project_specs`, `refresh_project_specs_layout`)
    - `report: null`
  - Exit status remains nonzero and stderr retains `Validation error: VALIDATE_TIMEOUT_OR_LOCK: ...` (preserving all existing CLI and text-mode contracts).
- **Worker progress snapshot schema (`DECAPOD_VALIDATE_PROGRESS_PATH`)**:
  - Extends `{ gate, state, elapsed_ms }` additively with optional `completed_actions: Vec<ValidationHealAction>` while remaining backwards-compatible with legacy progress payloads omitting `completed_actions`.

## Proof Evidence Persistence, Typed Unrecorded Diagnostics, and Durable Reconciliation Contracts (#2196)

- **CLI (`src/decapod/cli.rs::ProofSubCommand`, `src/decapod/core/proof.rs`)**:
  - Adds `decapod govern proof reconcile [--operation-id <ID>]` (`ProofSubCommand::Reconcile`), emitting `ProofReconcileReport` (`schema = "decapod.proof.reconcile.v1"`, `reconciled`, `already_recorded`, `conflicts`, `failed`, `items`) and exiting non-zero with `PROOF_OBSERVATION_CONFLICT` or `PROOF_OBSERVATION_UNRECORDED` if any item conflicts or remains unrecorded.
  - `decapod govern proof run` emits structured `ProofRunSummary` diagnostics on stderr and exits non-zero with `PROOF_OBSERVATION_UNRECORDED` whenever durable persistence fails, preserving each proof's independent `execution_verdict` (`pass`/`fail`), `exit_code`, `operation_id`, `journal_event_id`, `evidence_status`, and `persistence_failure_kind` separately from normal recorded execution failures (`"Required proof plan is incomplete or failed"`).
  - `decapod govern health get --id <claim>` prints an explicit `HEALTH_CACHE_PROJECTION_DEGRADED` warning to stderr when the non-authoritative `health_cache` write fails while still succeeding with authoritative `HealthState`.
- **Rust & RPC contracts (`src/decapod/core/proof.rs`, `src/decapod/plugins/health.rs`, `src/decapod/core/rpc.rs`)**:
  - Exports `ProofEvidenceStatus` (`recorded`, `unrecorded`, `outcome_unknown`), `ProofPersistenceFailureKind`, `ProofReconcileItemStatus`, `ProofReconcileItem`, `ProofReconcileReport`, `compute_proof_definition_digest`, `classify_persistence_error`, and `reconcile_proof_observations` alongside extended `ProofResult`, `ProofEvent`, and `ProofRunSummary` (`unrecorded`, `evidence_complete`).
  - Exports `health::ClaimSyncOutcome`, `health::ProofObservationWriteOutcome`, `health::ObservedProofRecordInput`, `health::HealthProjectionDegradation`, `health::HealthReadResult`, `health::ensure_claim`, `health::record_observed_proof_with_operation_id`, and `health::get_health_with_projection_status`.
  - Classifies `PROOF_OBSERVATION_UNRECORDED`, `PROOF_EVIDENCE_UNRECONCILED`, and `CLOUD_OUTCOME_UNKNOWN` as `unknown_outcome_readback_required` (`recovery_mode = "readback_before_retry"`) in `rpc::derive_failure_recovery`, preventing blind retry recommendations.
- **Verification suites (`tests/unit/core/proof_tests.rs`, `tests/unit/plugins/health_tests.rs`, `tests/unit/core/cloud_proof_tests.rs`, `tests/health_inspection_2194.rs`)**: Covers duplicate vs conflicting/invalid claim sync, injected `proof_events` failures after passing and failing checks with existing stale passes, zero-rerun restart reconciliation, idempotent replay, payload conflict rejection, policy/scope denial, lock/IO classification, Cloud fail-closed & `outcome_unknown` readback reconciliation, and non-blocking `health_cache` degradation on the real compiled CLI.

## Plain `todo done` Durable Pre-Write Broker Receipt & Scoped Lease Conflict Contract (#2118)

- **Shared delegated-grant predicate (`src/decapod/core/effective_grant.rs`)**: Exposes `pub(crate) fn task_requires_delegated_grant_on_conn(conn, task_id) -> Result<bool, DecapodError>` shared between `enforce_task_request_if_delegated` and `todo.rs::exclusive_lease_completion_gate_on_conn`.
- **Pre-write completion denial & broker receipt (`src/decapod/core/todo.rs`, `src/main.rs`, `src/decapod/core/group_broker.rs`)**:
  - `TodoCommand::Done` and `complete_task_for_actor` map pre-write `enforce_task_operation_if_delegated(..., "todo.done", ...)` rejections through `map_todo_done_grant_denial` to `DecapodError::MutationRejectedBeforeWrite`, appending the supported completion path (`decapod todo claim --id <id>` + `decapod todo done --id <id> --validated` after proof, or `--validated --commit <sha>` for historical proof) when custody or lease state is missing or expired (`GRANT_CUSTODY_NOT_HELD`, `GRANT_LEASE_UNSPECIFIED`, `GRANT_LEASE_EXPIRED`).
  - Pre-transaction `PolicyDenied` failures from `update_status_with_verification` in `TodoCommand::Done` also map to `MutationRejectedBeforeWrite`, matching `TodoCommand::Archive`.
  - Under the Unix group broker, internal child processes exit with `PRE_MUTATION_POLICY_DENIAL_EXIT`, persisting a terminal `NOT_COMMITTED` row in `request_dedupe` (`commit_marker = None`, `retry_after_ms_hint = None`, `result_envelope.error = "BROKER_POLICY_DENIED"`) instead of `BROKER_UNKNOWN`; same-ID replay returns the stored denial without re-executing the child.
- **Exclusive-lease conflict guidance (`src/decapod/core/todo.rs::exclusive_lease_completion_gate_on_conn`)**: Scoped or delegated tasks advise completing with `--validated` after proof while holding custody (explicitly noting that yielding denies plain completion), while unscoped tasks retain `"complete with --validated after proof, or yield the lease first"` and persist completion across `todo claim -> todo yield -> todo done`.
- **Regression coverage (`tests/group_broker.rs`)**: `yielded_scoped_task_completion_denial_is_durable_without_reexecution` and `yielded_unscoped_task_claim_yield_done_persists_completion` verify both scoped and unscoped `claim -> yield -> done` sequences through the real Unix group broker, SQLite `tasks` and `request_dedupe` state, exact-once `pre_exec` hook counts on same-ID replay, and absence of `BROKER_UNKNOWN`.

## Bounded Evidence Reference Resolution CLI, RPC & HTTP Contract (#2127)

- **RPC & HTTP surface (`src/decapod/core/observability_projections/server.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**:
  - Adds strictly read-only, non-authoritative, sessionless operation `observe.evidence_ref` (`schema_version = "decapod.observe.v1"`, `projection_schema_version = "decapod.observe-evidence-ref.v1"`, `read_only = true`, `authoritative = false`, `reference_is_not_authority = true`, `reference_is_not_proof = true`, `response_digest_is_not_proof = true`) to `ALLOWLISTED_OBSERVE_RPC_OPS`, `dispatch_observe_rpc_op`, `interop::RPC_OPS`, `static_capabilities()`, `lib.rs` read-only/worktree/session allowlists, and loopback HTTP `GET /observe/v1/evidence-ref` + `POST /rpc/v1`.
  - Accepts `EvidenceRefQuery { reference, references (capped at 32), authority, expected_repo_id, list_available, kind_filter, limit }` where empty `{}` params return compact `available_handles` (`EvidenceRefHandle`) without full payloads. Each `ResolvedEvidenceRef` carries `status` (`resolved | denied | stale | superseded | partial | unavailable | unsupported`), `reason_code`, `recovery_hint`, `applicability` (`EvidenceApplicability`), redacted `compact_summary`, sanitized `metadata`, optional bounded `excerpt`, bounded `related_refs`, optional `historical` (`HistoricalRevisionDetails`), and `byte_accounting` (`ByteAccounting`).
- **CLI (`src/decapod/cli.rs::ObserveCommand::EvidenceRef`, `src/decapod/lib.rs`)**:
  - Adds `decapod observe evidence-ref [--dir <PATH>] [--kind <KIND>] [--subject-id <ID>] [--repo-id <ID>] [--scope <SCOPE>] [--revision <REV>] [--digest <SHA256>] [--expected-ref <REF>] [--purpose <PURPOSE>] [--max-bytes <N>] [--include-excerpt] [--include-relations] [--list-available] [--limit <N>] [--format json|text]`.
- **Datastore logical contract & verification (`docs/datastore-v2/logical_contract_v1.json`, `tests/observability_projections.rs`, `tests/datastore_contract.rs`, `tests/interop_conformance.rs`, `tests/agent_interop_conformance.rs`)**:
  - Reconciles `observe.evidence_ref` 1-to-1 in `read_side_observation_operations` (`local_support = "implemented_operational"`, `cloud_support = "specified_pending_hosted_parity"`) with recomputed `inventory_digest`. `issue_2127_bounded_evidence_ref_resolution_fail_closed_and_historical_audit` verifies cross-kind ID isolation, compact-vs-full payload savings, redaction, all 7 typed outcomes, historical accepted-branch audit + rewritten-ref detection, loopback HTTP/RPC/CLI parity, and byte-for-byte read-only identity on SQLite/WAL/SHM and Git.

## Qualified Read-Only Evidence Projection Contract & Capability Matrix (#2239)

- **Additive `decapod.observe.v1` schema qualification (`src/decapod/core/observability_projections/qualification.rs`, `validation_plan.rs`, `specs.rs`, `timeline.rs`, `workspace.rs`, `pr_manifest.rs`, `provenance.rs`, `telemetry.rs`, `supervisory.rs`)**:
  - Preserves all 8 `ALLOWLISTED_OBSERVE_RPC_OPS` and existing JSON fields (`#[serde(default)]` additive extensions) while exposing `endpoint_semantics: EndpointSemantics`, `coverage: BoundedCoverage` (`totals_semantics`: `exact` | `capped` | `unknown`, `partial_response`, typed `missing_fields` / `denial_reasons` / `staleness_reasons`), and `snapshot.backend_profile` / `snapshot.implicit_fallback_occurred`.
  - Extends `ValidationPlanProjection` with `dispositions: EvidenceDispositions`, `applicable_receipt: ExactReceiptBinding`, `historical_receipts: Vec<ExactReceiptBinding>`, and `relationship_paths: Vec<TypedRelationshipEdge>` (also exposed on `SpecsGovernanceProjection`), and adds `publication_disposition: PublicationDisposition` on `PrManifestProjection`.
  - Exports `build_observation_capability_matrix() -> ObservationCapabilityMatrix`, `validate_requested_schema_version`, and `resolve_and_validate_backend_profile`.
- **CLI, RPC, and HTTP query negotiation (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/observability_projections/server.rs`)**:
  - Extends `decapod observe validation-plan` and `GET /observe/v1/validation-plan` with optional `--subject-sha`, `--expected-repo-id`, `--expected-task-id`, `--expected-policy-revision`, `--expected-custody-holder`, `--expected-lease-generation`, `--expected-grant-ref`, `--backend-profile`, and `--schema-version` (plus `X-Decapod-Observe-Version` header on `/observe/v1/*`).
  - Fails closed with `UNSUPPORTED_SCHEMA_VERSION` on unsupported versions, `BACKEND_PROFILE_MISMATCH` on Local/Cloud profile mismatches, and canonical blockers (`POLICY_REVISION_MISMATCH`, `OBLIGATION_UNMET`, `WRONG_REPOSITORY_SCOPE`, `WRONG_TASK_SCOPE`, `WRONG_GRANT_SCOPE`, `EXPIRED_GRANT_SCOPE`, `CUSTODY_CHANGED`, `CUSTODY_BINDING_DRIFT`, `EXPIRED_HEALTH_CLAIM`, `UNHEALTHY_CLAIM_FAILED`, `MISSING_EVIDENCE_REFERENCE`, `FORGED_OR_STALE_REFERENCE`, `UNVERIFIED_SUCCESS_STRING_REJECTED`, `AUTHORIZATION_WITHOUT_EXECUTION`) whenever exact binding or health fails.
- **Conformance documentation & regression suite (`docs/conformance/observed-read-only-evidence-qualification-v0.183.md`, `tests/observability_projections.rs`)**:
  - Publishes the supported operation/capability matrix, minimal versioned read-side consumer example, explicitly separated unsupported paths, and pinned released `v0.183.0` (`a4f44db8...6d0e01`) black-box measurements.
  - Appends `issue_2239_candidate_a_historical_proof_preserved_after_head_moves_to_b_and_retirement`, `issue_2239_adversarial_binding_mismatch_matrix_same_sha_and_auth_without_execution`, `issue_2239_version_negotiation_scoped_identities_relationship_paths_and_capability_matrix`, and `issue_2239_local_and_cloud_profiles_no_implicit_fallback_nonmutating_and_budget` to the cataloged `tests/observability_projections.rs` integration suite.

## Bounded Proof-History Inspection & Coverage Contract (#2195)

- **Additive `decapod.health.inspection.v1` JSON schema (`src/decapod/plugins/health.rs`)**:
  - `ClaimInspection` preserves `claim_id`, `state`, `reason_code`, `reason`, `applicable_proof_at`, `freshness_until`, `applicable_proof_count`, and bounded `proof_event_ids` (top 8 lexicographically smallest IDs at `applicable_proof_at`), and adds `subject`, `claim_kind`, and `coverage: ProofHistoryCoverage` (`status`: `"exact_complete"` | `"partial_bounded_limit"` | `"unsupported"`, `authority_source`: `"canonical_proof_events"`, `cache_authoritative: false`, `history_complete`, `scanned_proof_events`, `event_scan_limit`, `historical_events_superseded`, `proof_event_ids_truncated`).
  - `decapod govern health list` (`BoundedHealthPage`) adds page-level `coverage: BoundedHealthPageCoverage` (`status`, `complete`, `page_complete`, `is_global_total`, `page_claim_count`, `claim_limit`, `event_scan_limit_per_claim`, `partial_claim_count`, `authority_source`, `cache_authoritative: false`) so bounded pages and capped claim histories are never conflated with exact verdicts or global totals.
  - Exceeding `event_scan_limit` (`INSPECTION_MAX_PROOFS = 4096`, or caller-configured `max_events_per_claim`) stops scanning early and returns `state = "ASSERTED"`, `reason_code = "PROOF_HISTORY_LIMIT"`, `coverage.status = "partial_bounded_limit"`, `history_complete = false`, `applicable_proof_count = 0`, and `proof_event_ids = []` — never conferring `VERIFIED` from partial history or derived `health_cache`.
- **Public Rust APIs (`src/decapod/plugins/health.rs`)**: Exports `list_health_bounded(store, options, now_secs)`, `BoundedHealthListOptions`, `BoundedHealthPage`, `BoundedHealthPageCoverage`, `ClaimInspection`, `HealthEvaluation`, `ProofHistoryCoverage`, and `ProofCoverageStatus`; rejects out-of-range limits with `HEALTH_INSPECTION_INVALID_LIMIT` / `HEALTH_INSPECTION_INVALID_EVENT_LIMIT` and Cloud backends with `HEALTH_INSPECTION_CLOUD_UNSUPPORTED`.
- **Verification (`tests/unit/plugins/health_tests.rs`, `tests/plugins/health.rs`, `tests/health_inspection_2194.rs`, `tests/datastore_contract.rs`)**: Covers `EXPLAIN QUERY PLAN` indexed lookup without temp B-tree, transactional/idempotent migration and wrong-key index refusal, 5,000-case randomized/adversarial reference-evaluator equivalence, non-N+1 `get_all_health` parity with orphan rows, bounded inspection coverage/subject bindings, >4096 fail-closed limit handling, poisoned `health_cache` non-authority, read-only byte-identity, and concurrent WAL writer snapshot consistency.

## Machine-Native Read-Only Claim Health Inspection CLI, RPC & Schema Contract (#2194)

- **CLI surface (`src/decapod/plugins/health.rs::HealthCommand`)**:
  - `decapod govern health inspect --id <ID> [--scope <SCOPE>]`
  - `decapod govern health list [--after <ID>] [--kind <KIND>] [--state <ASSERTED|STALE|CONTRADICTED|VERIFIED>] [--subject <SUBJECT>] [--scope <SCOPE>] [--limit <1..=64>]`
  - Preserves human-readable `decapod govern health get --id <ID>` output (`Claim: ...\nHealth: ...\nReason: ...`) for backward compatibility.
- **RPC & discovery surfaces (`src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`, `src/decapod/plugins/health.rs`)**:
  - Exposes read-only, session-free `health.inspect` (`HealthInspectParams { id, scope }`) and `health.list` (`HealthListParams { after, kind, state, subject, scope, limit }`, both `#[serde(deny_unknown_fields)]`) over `decapod rpc --op`, `decapod rpc --stdin`, and HTTP RPC (`http_rpc_handler_with_limits`).
  - Advertised in `decapod capabilities --format json`, `decapod data schema --deterministic` (`health_schema()` v`0.3.0`), `interop.manifest`, and `rpc --op schema.get --params '{"entity":"health_inspection"}'` (`health_inspection_json_schema()`).
- **Schema `decapod.health.inspection.v1` & typed error contract**:
  - Additive response fields preserve all `v0.180.0` keys (`schema`, `evaluated_at_epoch_s`, `claim`/`claims`, `truncated`, `next_after`) and add `inspection_status: "ok"`, `read_only: true`, `cache_refreshed: false`, `authoritative_readiness: false`, `snapshot_consistency: "single_read_transaction"`, `scope`, `limit`, `returned`, `scan_limited`, plus per-claim `subject`, `kind`, `matched_by` (`"exact_id" | "subject_alias"`), `verified`, `evidence_present`, and `proof_event_ids_truncated`.
  - Typed failure codes mapped in `core::rpc::classify_failure`: `HEALTH_INSPECTION_CLOUD_UNSUPPORTED`, `HEALTH_INSPECTION_SCOPE_DENIED`, `HEALTH_INSPECTION_PARAMETERS`, `HEALTH_INSPECTION_INVALID_LIMIT`, `HEALTH_INSPECTION_INVALID_STATE`, `HEALTH_STORE_UNAVAILABLE`, `HEALTH_STORE_UNINITIALIZED`, `HEALTH_STORE_INVALID`, `HEALTH_CLAIM_AMBIGUOUS`, and `HEALTH_CLAIM_NOT_FOUND`.
- **Verification (`tests/health_inspection_2194.rs`, `tests/unit/plugins/health_tests.rs`)**: Real-binary E2E and unit tests verify discovery/drift, all health states and unknown/malformed evidence, exact-vs-alias resolution, dropped/poisoned `health_cache`, `0444` read-only DB file permissions, corrupted/uninitialized/missing stores, state/kind/subject pagination and bounded scan continuation, scope denials, HTTP RPC parity, and Cloud fail-closed behavior with unchanged DB/WAL bytes.

## Headless Execution Mode & Typed Escalation Interfaces (#2271)

- **Global CLI flag (`src/decapod/cli.rs::Cli`, `src/decapod/core/headless.rs`)**:
  - `decapod --headless <command>` (global clap flag, equivalent to truthy `DECAPOD_HEADLESS`): disables interactive TTY prompts and browser launches, forces structured JSON diagnostics, and enables typed headless escalation exit code `42` (`HEADLESS_ESCALATION_EXIT_CODE`) on `human_decision` and `blocked` reflection dispositions.
- **Reflection & Cold-Resume CLI (`src/decapod/cli.rs::PlanCommand::Reflect`, `src/decapod/lib.rs`)**:
  - `decapod govern plan reflect (--request <JSON> | --stdin | --status [--task-id <ID>]) [--format json|text]`: executes bounded reflection (`mentor::reflection::submit`) or read-only cold status inspection (`core::headless::inspect_persisted_escalation`).
  - For stale context, `govern plan check-execute` and replay of a stale submission return `REFLECTION_CONTEXT_CHANGED` without changing the journal (#2917). Both text and headless diagnostics advise re-querying only while rounds remain. A successful final round remains valid until its context or custody changes.
  - With `state=stale` and `resume_handle.remaining_rounds=0`, preserve work and receipts and seek independent human direction for a fresh governed task. Under unchanged custody a new valid submission can only record the separate terminal stop. Subsequent execution checks return `REFLECTION_BUDGET_EXHAUSTED`. An execution block on the last receipt itself still reports `REFLECTION_BLOCKED: <reason>`.
- **Typed JSON Envelopes (`src/decapod/core/headless.rs`, `src/decapod/core/rpc.rs`)**:
  - `HeadlessEscalationEnvelope` (`schema = "decapod.headless-escalation.v1"`): `{ schema, disposition, state, reason, reason_code, decision_id, blocker_id, resume_handle, subject, required_authority, human_action_required, execution_blocked, terminal, completion_proven: false, contains_cli_admin_noise: false }`. Emitted at top-level JSON on stdout with exit code `42` for headless `govern plan reflect` and `infer orientation --reflection`, and as optional `result.headless_escalation` (omitted when non-headless) with exit code `42` for headless `rpc --op mentor.obligations`.
  - `HeadlessResumeStatus` (`schema = "decapod.headless-resume-status.v1"`): `{ schema, has_reflection, task_id, state, disposition, authority_arrived, resume_ready, execution_blocked, terminal, completion_proven: false, resume_handle, escalation, contains_cli_admin_noise: false }` returned with exit code `0` by `govern plan reflect --status`.
- **Backwards compatibility & qualification (`tests/headless_forge_interop_2216.rs`, `tests/infer_precision.rs`)**:
  - Non-headless invocations preserve existing exit code `0` and legacy `OrientationPacket` / `MentorObligationsResult` shapes unchanged. Real-binary tests verify `--headless` and `DECAPOD_HEADLESS=1` with `Stdio::null()`, exit code `42`, P0 `#1949/#2294` CLI-noise sanitization, durable cold resume after independent policy approval and plan-question resolution, and legacy non-headless parity.

## Single-Shot Lifecycle Boundary Contract (`decapod.native-boundary.v1`, #2273)

- **Additive `Boundary` variants (`src/decapod/core/interop/native_boundary.rs`, invoked via `decapod infer boundary --input <json>`)**:
  - `kind: "begin_run"` (`Boundary::BeginRun { prompt, task_id?, query?, host_administered_duties? }`): Runs in-process `agent_eval::evaluate_prompt(&prompt)` before any subprocess dispatch; blocks immediately (`native_exit_success: false`, `kernel_execution_blocked: true`, `blocked_at: "prompt_eval"`, `init: null`, `context: null`) when `status != "allow"`. On `"allow"`, delegates to `agent.init` and `context.resolve` and returns `{ stage: "begin_run", success, blocked_at, prompt_eval, init, context, per_effect_admission_still_required: true, host_administered_duties, host_duties_authority }` with `grants_trust: false`, `grants_approval: false`, `waives_per_effect_admission: false`, and `waives_proof: false`. Rejects non-mechanical or unknown duty labels with `NATIVE_BOUNDARY_UNSUPPORTED_HOST_DUTY`.
  - `kind: "record_evidence"` (`Boundary::RecordEvidence { run_id, modified_files?, checks?, observations?, observation_sha256? }`): Validates bounded, secret-free inputs (`MAX_BATCH_ITEMS = 64`, relative paths only, `trajectory::parse_check_spec` check syntax, 64-hex optional SHA-256) and delegates in one call to `decapod govern trajectory record` with `--evidence "host_reported_evidence; not independently verified completion"`. Returns `{ stage: "record_evidence", success, run_id, evidence_provenance, per_effect_admission_still_required: true, trajectory }` with `publication_ready: false` and `merge_authorized: false`.
  - `kind: "finalize"` (`Boundary::Finalize { run_id?, checkpoint_id?, summary?, validate? }`): Composes optional `govern artifacts checkpoint`, optional `govern trajectory status`, and canonical `decapod validate --format json` (default `validate = true`). Returns `{ stage: "finalize", success, verdict, blocked_at, per_effect_admission_bypassed: false, per_effect_admission_still_required: true, proof_fabricated: false, validation_executed, publication_ready, merge_authorized, checkpoint, trajectory_status, validation, recovery }`, setting `publication_ready = true` strictly when canonical full-readiness validation passes with empty blockers and `merge_authorized = true` strictly when forge admission also proves it.
- **Verification (`tests/unit/core/native_boundary_tests.rs`, `tests/activation_conformance.rs`)**: Covers positive and duplicate invocations, prompt injection blocked pre-dispatch, unknown/authority host duty rejection, secret-bearing/malformed batch rejection, protected-branch and conflicting-actor custody refusal, and non-waivable proof truth checks.

## `workspace.attach` and `workspace.detach` RPC, `interop.manifest`, and `native_boundary` Contracts (#2270)

- **RPC operations (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**:
  - `workspace.attach` (`rpc:workspace.attach`, `session_required = true`): accepts `{"task_id": "<id>", "external_ref": "<optional-label>"}` (`deny_unknown_fields`) and returns `{ status, ownership_kind, task_id, agent_id, lease_generation, branch, repository_id, worktree_id, external_ref, worktree_path, can_work, blockers, required_actions }`.
  - `workspace.detach` (`rpc:workspace.detach`, `session_required = true`): accepts `{}` (`deny_unknown_fields`) and returns `{ status, detached, worktree_path, branch, task_id, ownership_kind, worktree_preserved }`, failing closed with `WORKSPACE_DETACH_MANAGED_REFUSED` on `decapod_managed` worktrees.
- **Native boundary JSON schema (`src/decapod/core/interop/native_boundary.rs`)**:
  - `{"kind": "workspace_attach", "task_id": "<id>", "external_ref": "<optional-label>"}` and `{"kind": "workspace_detach"}` under `decapod.native-boundary.v1` (`decapod infer boundary --input <file>`).
- **Conformance coverage (`tests/external_workspace_2215.rs`, `tests/interop_conformance.rs`, `tests/agent_interop_conformance.rs`)**: `external_workspace_rpc_interop_manifest_and_native_boundary_parity_2270` verifies `interop.manifest` advertisement, clean `interop.drift.check`, RPC attach/detach preserving external worktree files, `decapod infer boundary` round-trip, and fail-closed refusal on managed worktrees.

## Forge-Agnostic Proof Carrier Configuration, CLI, RPC & Evidence Interfaces (#2272)

- **Configuration schema (`src/decapod/core/proof.rs::ProjectProofConfig`, `src/decapod/core/proof_carrier.rs`, `src/decapod/cli.rs::InitConfig`)**:
  - Adds optional `[proof.carrier]` (`ProofCarrierConfig`, `#[serde(deny_unknown_fields)]`, preserved across `decapod init` via `existing_carrier`) with `schema = "decapod.proof-carrier.v1"`, `forge` (`github|forgejo|gitea|gitlab|self_hosted_git|local_git`), `executor` (`pinned_local_command|pinned_local_container|forgejo_actions|gitea_actions|gitlab_ci|custom_runner`), `[proof.carrier.git_acceptance]`, optional `[proof.carrier.container]`, and optional `[proof.carrier.external_runner]`. Documented in `core::proof::schema()`.
- **CLI & RPC surfaces (`src/decapod/cli.rs::ValidateCli`, `src/decapod/core/rpc.rs::ValidateRunParams`, `src/decapod/lib.rs`)**:
  - Adds optional `--carrier-proof <FILE>` on `decapod validate` (and `carrier_proof` on RPC `validate.run`, plus fallback `DECAPOD_CARRIER_PROOF_PATH` or accepted `external_runner.attestation_file`), rejected in partial `ci_local` and `project_prerequisites` scopes.
  - Exposes `carrier` (`CarrierReadinessSummary`: `schema`, `forge`, `executor`, `policy_digest`, `git_acceptance`, optional `container_measurement`, optional `external_proof`) on `ValidationReport` (omitted when absent) and `decapod validate --format json` alongside `delivery_tier`, `forge`, `publication_ready`, `git_published`, and `forge_admitted`.
  - Recognizes `FORGEJO_ACTIONS=true`, `GITEA_ACTIONS=true`, and `GITLAB_CI=true` in `ValidationScope::public_validate()` as `scope = "ci_local"` (`publication_ready = false`), and discovers `.forgejo/workflows/*` and `.gitea/workflows/*` in `init_reconciliation::discover_source_inventory`.
- **Verification suites (`src/decapod/core/proof_carrier.rs`, `src/decapod/validation_scope.rs`, `src/decapod/core/init_reconciliation/tests.rs`, `tests/headless_forge_interop_2216.rs`)**:
  - Covers config validation, candidate mutation refusal (`CARRIER_POLICY_NOT_ACCEPTED`), real SSH-signed commit verification + rogue-signer rejection, pinned container runtime measurement + in-checkout binary rejection, Ed25519 external `CarrierProofEnvelope` verification + negative controls, Forgejo/Gitea workflow discovery, and real-binary end-to-end `decapod validate --format json` readiness without `gh` or GitHub/Buildkite.

## Tiered `context.resolve` RPC & Native Boundary Contract (#2274)

- **Request parameters (`src/decapod/core/rpc.rs::ContextResolveParams`)**:
  - Optional `tier: "minimal" | "standard" | "full"` (defaults to `"standard"`; unrecognized tier strings fail closed with `ValidationError`).
  - Optional `host_administered_duties: string[]` (up to 32 bounded, non-empty, secret-free labels; invalid entries fail closed and never relax mandates or enforcement).
- **Additive response fields (`src/decapod/core/rpc.rs::ContextResolveResult`)**:
  - `tier`: active projection tier (`"minimal"`, `"standard"`, or `"full"`).
  - `omitted_sections`: omitted bulky/duplicated sections for `"minimal"` tier (e.g., `"scoped_fragments"`, `"local_project_specs.prose"`, `"context_capsule.duplicated_prose"`, optional `"authority_chain"` when empty, and `"fragments"` when `limit: 0`).
  - `drill_down_ops`: canonical `context.resolve` (`standard`/`full`) and `context.capsule.query` commands to expand omitted prose on demand.
  - `runtime_administered_duties`: deduplicated host-administered lifecycle duties echoed back for model-facing prompt clarity.
- **Verification suite (`tests/context_capsule_rpc.rs`)**: `rpc_context_resolve_tiered_minimal_projection_reduces_envelope_without_dropping_mandatory_facts` verifies `< 50%` serialized envelope size for `"minimal"` vs `"standard"`, identical `governed_plan`/`mandates`/`allowed_next_ops`/`resolved_authority`/`canonical_paths`/`knowledge`/`security`, `limit: 0` fragment omission, `"full"` parity, deduplicated `host_administered_duties`, and fail-closed rejection of unknown tiers and blank duties.

## Observation-Bound Conditional Mutation CLI, RPC, and Library Interfaces (#2126)

- **CLI flags (`src/decapod/core/todo.rs::TodoCommand`, `src/decapod/cli.rs::KnowledgeCommand`)**:
  - Adds optional `--expected-revision <i64>` to `decapod todo {edit, comment, done, archive}` (and reflects `expected_revision` + `revision` in `todo::schema()`).
  - Adds optional `--expected-supersedes-id <ID>` to `decapod data knowledge add` (reflected in `knowledge::schema()` and wired through hosted `cloud_context::run_command`).
- **RPC & Rust library surfaces (`src/decapod/core/rpc.rs`, `src/decapod/lib.rs`, `src/decapod/core/todo.rs`, `src/decapod/plugins/knowledge.rs`)**:
  - Extends `TodoDoneParams` with `#[serde(default)] pub expected_revision: Option<i64>` and `store.upsert` (`entity: "knowledge"`) with optional `payload.expected_supersedes_id` (and `supersedes_id`/`supersedes`), preserving `interop.drift.check` parity with zero new op names.
  - Exports `todo::edit_task_with_expected_revision`, `todo::comment_task_with_expected_revision`, `knowledge::add_scoped_knowledge_conditional`, `knowledge::supersede_knowledge_conditional`, `DecapodError::revision_conflict`, and `DecapodError::parse_revision_conflict_details` while preserving existing signatures (`edit_task`, `comment_task`, `update_status`, `add_scoped_knowledge`, `supersede_knowledge`).
  - Emits typed RPC error `code: "revision_conflict"` with `details.{resource_id, expected_revision, observed_revision, failure_class: "stale_state_reread_required", retry_safe: false}` and fail-closed `CLOUD_CONDITIONAL_REVISION_UNSUPPORTED` on unvalidated Cloud `todo done --expected-revision`.
- **Verification (`tests/concurrency_state_machine_2174.rs`, `tests/cloud_command_path.rs`)**: Covers barrier-synchronized concurrent conditional todo/knowledge mutations (exactly 1 accepted + 1 `REVISION_CONFLICT`), non-conflicting parallel work, valid re-observation + retry, real-binary CLI/RPC parity, lost-ack `DECAPOD_GROUP_BROKER_REQUEST_ID` idempotent replay vs `BROKER_DEDUPE_PAYLOAD_MISMATCH`, `interop.drift.check`, and Cloud fail-closed refusal.

## Bounded Typed Evidence-Query Plan & Deterministic Replay RPC Contract (#2050)

- **Versioned AST & receipt schemas (`src/decapod/core/evidence_query.rs`)**:
  - Exports `EVIDENCE_QUERY_PLAN_SCHEMA_VERSION` (`"decapod.evidence-query-plan.v1"`), `EVIDENCE_QUERY_RESULT_SCHEMA_VERSION` (`"decapod.evidence-query-result.v1"`), and `EVIDENCE_TAXONOMY_REVISION` (`"decapod.semantic-taxonomy.v1"`).
  - Selection AST: `EvidenceQueryPlan` (`#[serde(deny_unknown_fields)]`) over `EvidenceTarget::{Source, Knowledge, Relationship}`, `EvidenceQueryMode::ReadOnly`, bounded `scope`, `topic`, `entity_kinds: Vec<SemanticEntityKind>`, `claim_kinds`, `symbol_codes`, `RelationshipTraversalSpec` (`relation_kind`, `from_entity_kind`, `to_entity_kind`, `edge_types`, `direction: TraversalDirection`, `seed_ids`, `seed_entity_kind`, `max_depth <= 2`, `max_nodes <= 64`, `max_edges <= 128`), `TimeIntervalFilter`, `as_of`, `statuses: Vec<EvidenceStatus>`, `authority_classes: Vec<AuthorityClass>`, `order_by: EvidenceOrder`, `limit` (`1..=32`), `max_bytes` (`1..=65536`), `PinnedSnapshotAnchor`, `EvidenceQueryCursor`, `stages: Vec<DependentStageSpec>` (`<= 2`), and `revoked_grants`.
  - Replayable read receipt: `EvidenceQueryResult` (`read_only = true`, `authoritative = false`, `status: EvidenceQueryStatus`, `plan_digest`, `normalized_plan`, `snapshot_revision: SnapshotRevision`, `results: Vec<EvidenceRecord>`, `coverage: EvidenceCoverage`, `next_cursor: Option<EvidenceQueryCursor>`, `dispositions: EvidenceDispositions`, and `result_digest`), plus entrypoints `admit_evidence_query_plan`, `admit_evidence_query_plan_value`, `execute_admitted_plan`, `evaluate_evidence_query`, and `evaluate_evidence_query_value`.
- **Governed RPC & interop surfaces (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/core/observability_projections/provenance.rs`, `src/decapod/lib.rs`)**:
  - Registers read-only, session-free `context.evidence.query` (`rpc_handlers::handle_context_evidence_query`) in `RPC_OPS`, `static_capabilities()`, `is_read_only_rpc_op`, `provenance::purpose_for_op` (`"typed_evidence_query_consultation"`), and `lib.rs` read-only/worktree/session/awareness allowlists.
  - Extends `ContextResolveParams` with optional `evidence_plan: Option<serde_json::Value>` and `ContextResolveResult` with optional `evidence_query: Option<EvidenceQueryResult>` (`skip_serializing_if = "Option::is_none"` for 100% backward compatibility when omitted).
- **Verification suites (`src/decapod/core/evidence_query.rs`, `tests/context_capsule_rpc.rs`, `tests/interop_conformance.rs`)**: Covers unit and real-binary deterministic replay, cursor pinning, fail-closed rejection of unknown operators/SQL escapes/unbounded limits/mutating intents, cross-scope reachable node denial, time-interval and authority-class provenance preservation, stale-source detection, partial/truncated coverage disclosure, and interop read-only dispatch probing.

## Detector Qualification, Observed Coverage, and Review-Finding Contracts (#2147)

- **Core Rust contract (`src/decapod/core/detector_qualification.rs`)**: Exports `DETECTOR_QUALIFICATION_SCHEMA` (`"decapod.detector-qualification.v1"`), `EvidenceClass` (`deterministic_detector` | `advisory_model_review`), `CandidateBinding`, `ScopeBucket` (`checked` | `unchecked` | `excluded` | `unknown`), `ScopeAccounting`, `DetectorExecutionOutcome` (`clean` | `violation_detected` | `unexpectedly_empty` | `incomplete_scope` | `qualification_failed` | `interrupted` | `unavailable` | `not_applicable`), `QualificationKey`, `QualificationControlReceipt`, `qualify_or_reuse`, `DetectorEvidenceRecord::{evaluate, verify_applicability, to_blockers}`, and `ReviewFindingLedger::{record_rejected_hypothesis, evaluate_challenge, substitutes_for_deterministic_detector_proof}`.
- **Gatekeeper CLI & library surface (`src/decapod/core/gatekeeper.rs`, `src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Adds `gatekeeper::run_gatekeeper_qualified`, `gatekeeper::qualify_gatekeeper_controls`, `gatekeeper_ruleset_digest`, `gatekeeper_coverage_mode_digest`, and optional `--format text|json` on `decapod govern gatekeeper check`, returning structured `{ passed, violation_count, violations, evidence }` in JSON mode and compact observed-coverage + qualification status in text mode while failing closed whenever `!evidence.permits_clean_readiness`.
- **Validation runtime & observability projections (`src/decapod/core/validation_runtime.rs`, `src/decapod/core/observability_projections/validation_plan.rs`, `src/decapod/core/observability_projections.rs`)**:
  - Adds additive `detector_evidence: Vec<DetectorEvidenceRecord>` and `ValidationReport::apply_detector_evidence(&mut self, records, current_binding)` on `ValidationReport`, emitting deterministic blocker codes (`DETECTOR_QUALIFICATION_FAILED`, `DETECTOR_UNEXPECTEDLY_EMPTY`, `DETECTOR_INCOMPLETE_SCOPE`, `DETECTOR_INTERRUPTED`, `DETECTOR_UNAVAILABLE`, `DETECTOR_VIOLATION_DETECTED`, `DETECTOR_STALE_EVIDENCE`).
  - Adds `DetectorCoverageProjection`, `ValidationPlanProjection.detector_coverage`, and `project_validation_plan_with_detectors` so ordinary agents automatically discover applicable required detectors (`gatekeeper.safety`, `validation.publication_privacy`) through `observe.validation_plan` without manual workflow selection.
- **Verification suites (`tests/security_guarantee_assurance_1964.rs`, `tests/unit/core/gatekeeper_tests.rs`, `tests/unit/core/publication_privacy_tests.rs`, `src/decapod/core/validation_runtime/tests.rs`)**: Covers positive/clean control qualification, cache reuse and ruleset/version invalidation, misconfigured roots, missing/unreadable files, unexpectedly empty coverage, interrupted execution, authorized staged deletions, candidate staleness withdrawal, ordinary CLI discovery/failure/fix/retest workflow, and review-finding rejected-hypothesis retention.

## Claim Convergence Accountability, Non-Coverage Disclosures, and Retest Contracts (#2036)

- **Governed plan acceptance criteria APIs (`src/decapod/plan_governance.rs`, re-exported via `src/decapod/core/obligation_ledger.rs`)**:
  - Exports `CriterionAuthority`, `EvidenceProducerClass`, `CriterionRevision`, `AcceptanceCriterion`, `DeclareAcceptanceCriterionInput`, `ReviseAcceptanceCriterionInput`, `CriterionProofRecordInput`, `declare_governed_plan_criterion`, `record_governed_plan_criterion_proof`, and `revise_governed_plan_criterion`.
  - Adds backward-compatible `#[serde(default, skip_serializing_if = ...)]` fields `accepted_user_outcome`, `candidate_interpretation`, and `acceptance_criteria` to `GovernedPlan`.
- **Active claim convergence APIs (`src/decapod/core/governance_document.rs`)**:
  - Exports `ClaimCriterionRevision`, `ClaimChallengeStatus`, `ClaimChallenge`, `ClaimCorrection`, `AccountableClaimInput`, `record_claim_accountable`, `revise_claim_criteria`, `challenge_claim`, `resolve_claim_challenge_with_evidence`, `correct_and_retest_claim`, and `mark_claim_challenge_unresolved`, alongside additive optional fields on `ActiveClaim` (`has_open_challenges`, `open_challenge_ids`, `all_invalidated_proof_refs`). Preserves existing `record_claim` signature while retaining existing challenge/revision history on re-record.
- **Check non-coverage & readiness projection contracts (`src/decapod/core/trajectory.rs`, `src/decapod/core/obligation_ledger.rs`, `src/decapod/core/observability_projections/validation_plan.rs`, `src/decapod/core/observability_projections.rs`)**:
  - Exports `TrajectoryCheckDisclosure` on `TrajectoryArtifact`/`TrajectoryUpdate`, `CheckCoverageDisclosure`, `ClaimConvergenceReportInput`, and `build_completion_report_4d_with_convergence` on `CompletionReport4D`, and `ExecutedCheckCoverageDisclosure` on `ValidationPlanQuery` with additive non-coverage, environmental assumption, open challenge, and assumption-change fields on `PlannedCheckProjection`, `RequirementCoverageEntry`, and `ValidationPlanProjection` (`render_validation_plan_human` surfaces open challenges, uncovered mandatory obligations, out-of-scope counts, and unverified environmental assumptions).
- **Verification (`tests/unit/plan_governance_tests.rs`, `tests/unit/core/governance_document_tests.rs`, `tests/unit/core/trajectory_tests.rs`, `tests/obligation_ledger_tests.rs`, `tests/observability_projections.rs`)**: Covers post-result criterion rewrite proof invalidation, unauthorized rewrite refusal, unaddressed challenge blocking, stale pre-correction proof rejection, correction + fresh retest convergence provenance, green-but-wrong negative-control detection, material unresolved questions, check non-coverage vs out-of-scope separation, and zero-ceremony terse requests.

## Owning-Boundary Defect Reconciliation, Dependent Proof Invalidation, and Lifecycle Assessment Contracts (#2146)

- **Versioned schemas & Rust APIs (`src/decapod/core/obligation_ledger.rs`)**:
  - Exports `BOUNDARY_DEFECT_SCHEMA` (`"decapod.boundary-defect-reconciliation.v1"`), `DEPENDENT_PROOF_INVALIDATION_SCHEMA` (`"decapod.dependent-proof-invalidation.v1"`), and `LIFECYCLE_ASSESSMENT_SCHEMA` (`"decapod.lifecycle-state-assessment.v1"`).
  - Defect disposition types & evaluators: `DefectScopeDisposition`, `DefectBoundaryKind`, `DefectHandoffState`, `AuthorizedTradeoff`, `DefectImpactAssessment`, `DefectDispositionRecord`, `DefectAttemptedAction`, `BoundaryReconciliationRequest`, `BoundaryReconciliationRejectionCode`, `BoundaryHandoffPacket`, `BoundaryReconciliationReceipt`, `BoundaryReconciliationVerdict`, `evaluate_defect_reconciliation`, `reconcile_owner_handoff`, and `record_governed_plan_defect_disposition`.
  - Dependent proof invalidation types & evaluators: extends `InvalidationReason` with `DependencyRevisionChanged`, `ObservationChanged`, `ContractOrSpecRevised`, and `OwningBoundaryDefectOpen`; adds `DependencyProofBinding`, `CurrentDependencyRevision`, `DependentProofRecord`, `DependencyDriftDetail`, `InvalidatedProofEntry`, `DependentProofInvalidationReport`, `evaluate_dependent_proof_invalidation`, and `apply_dependent_invalidation_to_ledger`.
  - Governed lifecycle assessment types & evaluators: `LifecycleFindingKind`, `LifecycleFinding`, `LifecycleAssessmentReport`, `assess_governed_plan_lifecycle_at`, and `assess_obligation_lifecycle`.
- **Additive optional fields on existing governance artifacts (`src/decapod/plan_governance.rs`, `src/decapod/core/trajectory.rs`)**: Adds `#[serde(default, skip_serializing_if = "Vec::is_empty")]` fields `GovernedPlan.defect_dispositions`, `TrajectoryArtifact.defect_dispositions`, and `TrajectoryArtifact.dependent_proofs`, plus `TrajectoryArtifact::evaluate_dependent_proofs`, preserving byte-identical serialization for artifacts without defect/dependency records.
- **Verification (`tests/obligation_ledger_tests.rs`, `tests/unit/plan_governance_tests.rs`)**: Regression coverage across local custody repair, cross-boundary handoff and authority guardrails, direct and transitive dependent proof invalidation with unrelated-proof preservation, trajectory observation invalidation, and contradictory/delayed/advisory lifecycle recovery.

## Native Local WebAuthn Approval CLI & `v2` Receipt Contract (#2294)

- **CLI (`src/decapod/plugins/policy.rs::PolicyCommand::Request`)**: Adds `decapod govern policy request [--transition-id <64-hex>] [--scope <scope>] [--rationale <text>] [--consequences <text>] [--expires-in-seconds <secs>] [--timeout-seconds <secs>] [--bind-port <port>] [--no-browser] [--format text|json]`, executable by any `basic`-trust agent. On Local repositories emits the approval URL (`http://localhost:<port>/approve/<request-id>` plus `ssh -L` hint when headless) to stderr, blocks up to `timeout_seconds`, verifies the WebAuthn `UV=1` assertion fail-closed, consumes it into `approvals`/`events`, and emits `ConsumedTransitionReceipt` (`authority_basis = "webauthn_user_verified_receipt"`, `human_decision_maker = "webauthn:<key_id>"`).
- **Receipt & trust-store schemas (`src/decapod/core/local_approval.rs`, `src/decapod/core/repository_policy_approval.rs`)**: Extends `decapod.repository-policy-signers.v1` with optional `webauthn_keys` (`WebAuthnSignerKey { credential_id, public_key_hex, rp_id, sign_count, enrolled_at }`) and supports `decapod.repository-policy-approval.v2` (`WebAuthnSignedApproval`) in both `decapod govern policy request` and `decapod govern policy consume --receipt <path-or-json>`.
- **Diagnostics & docs (`src/decapod/core/repository_profile.rs`, `docs/agent/{repository-readiness,error-recovery}.md`, `tests/plugins/policy.rs`)**: `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` guides agents to `decapod govern policy request` alongside `decapod govern policy consume`, verified by `local_webauthn_approval_ceremony_enrolls_verifies_consumes_and_rejects_forgeries_2294`.

## Local Store Read Contention Diagnostics & Grant Rejection Contract (#2340)

- **Core DB helper (`src/decapod/core/db.rs`)**: Exposes `pub const LOCAL_READ_CONTENTION_CODE: &str = "LOCAL_STORE_READ_CONTENTION"`, `pub const DEFAULT_LOCAL_READ_CONTENTION_TIMEOUT: Duration`, `pub fn is_local_store_read_contention(&DecapodError) -> bool`, and `pub fn with_local_readonly_bounded<T, F>(db_path, timeout, operation, retry_guidance, f) -> Result<T, DecapodError>`.
- **Effective grant rejection variant (`src/decapod/core/effective_grant.rs`)**: Adds `GrantRejectionReason::LocalStoreContention { store, operation, detail, retry_guidance }` (serialized as `"code": "local_store_contention"`, classified as `GrantDecision::Unproven` in `decision_class()`, and rendered with `LOCAL_STORE_READ_CONTENTION` in `summary()`).
- **CLI & marker outputs (`src/decapod/plan_governance.rs`, `src/decapod/core/todo.rs`, `src/decapod/plugins/policy.rs`)**:
  - `decapod govern plan check-execute --todo-id <id> --format json` emits `LOCAL_STORE_READ_CONTENTION` marker JSON (`retryable: true`, `safe_readback`, `safe_retry`) under exclusive lock contention instead of raw SQLite `Busy`.
  - `decapod govern policy grant ... --format json` emits `decision: "unproven"` with `"code": "local_store_contention"` and `retry_guidance` under exclusive lock contention instead of raw SQLite `Busy`.
  - `decapod todo work-claim --id <id> --format json` and `decapod todo claim-status --id <id> --format json` execute via a single read-only Local snapshot and emit `LOCAL_STORE_READ_CONTENTION` (never `BROKER_UNKNOWN` or raw `Busy`) on exclusive lock timeout.
- **Regression suite (`tests/concurrent_worktree_integration_1469.rs`)**: `execution_checks_grants_and_claim_readback_handle_local_contention_2340` exercises two claimed worktrees across `BEGIN IMMEDIATE`, `BEGIN EXCLUSIVE`, cross-actor custody RBAC refusal (`custody_not_held`), and post-rollback recovery including `workspace publish --dry-run` exact `head_oid` verification.

## Actor-Attributed Health Autonomy API & CLI Contract (#2193)

- **Additive `AutonomyStatus` JSON schema (`src/decapod/plugins/health.rs`)**: Preserves `actor_id`, `tier`, `success_count`, `failure_count`, and `reasons`, and adds `advisory_only: true`, `authoritative_grant: false`, `evidence_code` (`"HEALTH_ACTOR_EVIDENCE_QUALIFIED"` | `"HEALTH_ACTOR_EVIDENCE_UNQUALIFIED"`), `scope`, `evaluated_at_epoch_s`, `attributed_claims`, and `unqualified_counts` (`missing_attribution`, `self_asserted`, `revoked`, `expired_or_stale`, `cross_scope`, `duplicate_ignored`).
- **Rust APIs (`src/decapod/plugins/health.rs`)**: Exports `get_autonomy_at(store, actor_id, now_secs)`, `record_observed_proof_for_actor(...)`, `revoke_actor_proof_evidence(...)`, and `ActorEvidenceUnqualifiedCounts`.
- **CLI & fail-closed contracts (`decapod govern health autonomy --id <actor>`)**: Executes read-only without mutating `.decapod/data/decapod.db`, fails closed with `HEALTH_ACTOR_NO_AUDIT` for unknown actors, returns `HEALTH_ACTOR_EVIDENCE_UNQUALIFIED` with zero counts when no qualified actor-attributed proofs exist, and fails closed with `HEALTH_AUTONOMY_CLOUD_UNSUPPORTED` on `[repo].backend = "cloud"`.
- **Verification (`tests/health_inspection_2194.rs`, `tests/unit/plugins/health_tests.rs`)**: Covers unknown actors, two actors with distinct histories, unattributed legacy proofs, self-asserted provenance, cross-scope proofs, duplicate passes, SLA expiry, revocation, observed failures, read-only byte-identity, and Cloud refusal.

## Supervisory Re-entry Projection & Phase 2 Read-Side Observation Contract (#2053, #2054, #2277)

- **RPC & HTTP observability surface (`src/decapod/core/observability_projections/server.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**:
  - Adds read-only, non-authoritative, session-free operation `observe.supervisory` (`schema_version = "decapod.observe.v1"`, `projection_schema_version = "decapod.observe-supervisory.v1"`, `read_only = true`, `authoritative = false`) to `ALLOWLISTED_OBSERVE_RPC_OPS`, `dispatch_observe_rpc_op`, `RPC_OPS`, `static_capabilities()`, and `lib.rs` read-only/worktree/session allowlists.
  - Accepts `SupervisoryReentryQuery { baseline_ref, since_seq, since_revision, task_id, intent_id, scope_filter, offset, limit }` (`limit` clamped `1..=256`, default `64`) and returns `SupervisoryReentryProjection` containing `baseline` (`is_observation_baseline_only: true`, `resolution_status`, `completeness`, `completeness_reasons`), `intent_constraint_delta`, paginated `material_decisions`, `assumption_proof_delta`, paginated P0-hygienic `actionable_human_dependencies`, `non_human_work_summary`, and four-bucket `epistemic_summary` (`observed_recorded_facts`, `agent_declared_rationales`, `supported_potential_consequences`, `unknowns`).
- **CLI (`src/decapod/cli.rs::ObserveCommand::Supervisory`, `src/decapod/lib.rs`)**:
  - Adds `decapod observe supervisory [--dir <PATH>] [--baseline-ref <REF>] [--since-seq <SEQ>] [--since-revision <REV>] [--task-id <ID>] [--intent-id <ID>] [--scope-filter <PREFIX>] [--offset <N>] [--limit <N>] [--format json|text]`.
- **Machine-consumable Phase 2 inventory contract (`docs/datastore-v2/logical_contract_v1.json`)**:
  - Adds `read_side_observation_operations` (`decapod.read-side-observation-coverage.v1`) enumerating all 8 `observe.*` operations with `operation_id`, `schema_version`, `read_only`, `authoritative`, `session_required`, `requires_snapshot_consistency`, `local_support`, `cloud_support`, `canonical_tables_read`, `non_db_artifacts_read`, and `temporal_and_revision_coordinates`, verified against `ALLOWLISTED_OBSERVE_RPC_OPS` in `tests/datastore_contract.rs`.
- **Verification suites (`tests/supervisory_reentry_2053_2054.rs`, `tests/datastore_contract.rs`, `tests/single_datastore.rs`, `tests/semantic_inventory_conformance_2277.rs`, `tests/observability_projections.rs`)**:
  - Covers material decision/supersession delta, changed assumptions and stale/failed proofs (ignoring `health_cache`), partial/unavailable/gapped baselines, P0 `#1949/#2294` CLI/admin noise suppression, zero fabricated causal links from names/timestamps, read-only byte-identity, bounded pagination, and `#2277` Phase 2 conformance.

## Agent-Executed Policy Receipt Consumption & Transition Diagnostics (#1949, #2294)

- **CLI (`src/decapod/plugins/policy.rs::PolicyCommand::Consume`)**: Adds `decapod govern policy consume [--transition-id <64-hex>] [--scope <scope>] (--receipt <path-or-json> | --github-pr <number> | --cloud-lookup | --cloud-decision-id <uuid>) [--format text|json]`, executable by any `basic`-trust agent without `DECAPOD_AGENT_ID=operator` or `core` trust. Emits `ConsumedTransitionReceipt` (`schema = "decapod.transition-approval-receipt.v1"`) separating `requesting_agent`, `executing_principal`, `human_decision_maker`, `decision_subject` (`scope`, `repo`, `base_sha`, `head_sha`, `tree_oid`, `transition_id`), and `resulting_effect`.
- **Configuration schema (`src/decapod/core/repository_profile.rs::RepositoryContract`)**: Adds optional `non_verification_paths: Vec<String>` (default empty, omitted from `command_contract_digest` when empty so existing digests stay byte-identical, `#[serde(deny_unknown_fields)]` preserved).
- **Recovery, guidance & error surfaces (`src/decapod/core/validation_runtime.rs`, `src/decapod/core/recovery_plan.rs`, `src/decapod/core/validation_rules.rs`, `src/decapod/plugins/policy.rs`, `docs/agent/{repository-readiness,config-schema,error-recovery}.md`, `docs/book/src/reference/config-toml.md`)**:
  - `ValidationGuidance::for_human_authorization_required()` sets `owner: "agent"` and `next_action: "request_human_authorization"`.
  - `build_recovery_input_from_symptoms` emits `op: "policy.transition.consume_receipt"` with `required_params: ["transition_id", "decision_receipt"]` (removing `govern.policy.approve` and `operator_identity`).
  - `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` and `PolicyTransitionDiagnostic` include `proof_relevant_changed_paths` with explicit classification reasons and zero `DECAPOD_AGENT_ID=operator` or raw `DECAPOD_REPO_TRANSITION_*` instructions.
- **Session boundary (`src/decapod/lib.rs`)**: `ensure_session_valid_in_dir` emits `PRIVILEGED_SESSION_AUTO_ACQUIRE_DENIED` whenever a privileged/reserved identity (`operator`, `decapod`, `cli`, or `trust_level > "basic"`) attempts execution without a pre-established authenticated session.

`SESSION_TRUST_UNAVAILABLE` identifies a policy classification failure during automatic issuance. GitHub review consumption and validation require the exact live review from a maintainer independent of the PR author and authenticated reader.

## Native actor isolation & supervised validation-worker contract (#2236)

- **Rust library APIs (`src/decapod/core/workspace.rs`, `src/decapod/core/validate.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/broker.rs`)**: Exposes `pub fn workspace::get_workspace_status_for_actor(invocation_dir, agent_id)`, `validate::evaluate_mandates_for_agent(project_root, store, mandates, agent_id)`, `validate::run_validation_for_actor(store, main_root, working_root, actor_id, verbose, refresh_specs, projections)`, `todo::add_task_for_actor(root, args, explicit_actor)`, and `DbBroker::with_caller_agent_id(agent_id)` while preserving existing CLI-boundary functions (`get_workspace_status`, `evaluate_mandates`, `run_validation`, `add_task`) unchanged.
- **Native RPC & worker error contracts (`src/decapod/lib.rs`)**:
  - `execute_library_rpc` (`workspace.status`, `agent.init`, `agent.registry.query`, `todo.add`, `store.upsert`, `validate.run`) enforces strict per-request session authentication (refusing wrong/cross-actor credentials with `INVALID_SESSION` and confining unauthenticated discovery to `can_work = false`), preserves CLI/CLI-RPC/native parity for `workspace.status`, rejects stale/wrong custody on `validate.run` with `workspace_protection`, runs authenticated native `validate.run` in-process via `validate::run_validation_for_actor`, refuses child worker self-exec when `allow_cli_worker_exec == false` with `VALIDATE_WORKER_UNSUPPORTED_PROFILE`, and distinguishes pre-effect `CANCELLED_PRE_EFFECT` from post-dispatch/in-flight `CANCELLED_EFFECT_UNCERTAIN_RECONCILE_REQUIRED` / `CANCELLED_UNCERTAIN_EFFECT`.
  - Supervised `__project-check-worker` requires `DECAPOD_VALIDATE_WORKER=1` and non-empty `DECAPOD_VALIDATE_ACTOR`, refusing missing actor (`VALIDATE_WORKER_FAILED: missing DECAPOD_VALIDATE_ACTOR`) and conflicting `DECAPOD_AGENT_ID` (`VALIDATE_WORKER_ACTOR_MISMATCH`).
- **Qualification suites (`tests/native_actor_isolation_2236.rs`, `tests/unit/lib_worker_isolation_2236_tests.rs`)**: Verifies separate-process conflicting ambient `DECAPOD_AGENT_ID`/`DECAPOD_SESSION_PASSWORD` isolation, barrier-synchronized concurrent competing claims and multi-repo calls, stale custody denial, CLI/RPC/native parity, worker env scrubbing, mid-flight cancellation, and unsupported-profile boundaries.

## Workspace GC, physical storage accounting, Dactyl 0.25.0 drivers, Propodus #299 retirement, and capacity policy contracts (#2034, #2035, #2072, #2161)

- **CLI (`src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Adds `decapod workspace gc [--dry-run] [--apply] [--before YYYY-MM-DD] [--json] [--legacy-plan] [--include-scratch] [--force]` (defaulting to dry-run unless `--apply` is set). The command preserves the existing `decapod workspace prune` ownership checks and `decapod workspace storage [--json]`.
- **RPC & capabilities (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**: Adds `workspace.gc` (`rpc_handlers::handle_workspace_gc`) and `workspace.storage` (`rpc_handlers::handle_workspace_storage`) to `RPC_OPS`, RPC dispatch, worktree/mandate/Cloud allowlists, and `static_capabilities()`.
- **Dactyl cleanup drivers, OverlayFS mount-ID guard & Propodus `#299` interfaces (`src/decapod/core/workspace_gc.rs`, `src/decapod/core/workspace_gc/scratch_driver.rs`, `src/decapod/core/workspace_ledger.rs`, `#2396`)**: Exposes `ForgeMergeObservation`, `DactylForgeMergeProvider`, `validate_forge_observation`, `verify_merge_with_forge_observation`, `retire_scratch_via_dactyl_driver` (backed by `OverlayFsAwareLocalScratchDriver` implementing `dactyl_db::RunnerBackendDriver`, surfacing `raw_receipt.detail` and sanitized `mount_boundary_diagnostic` on `DACTYL_SCRATCH_RETIRE_REFUSED` without raw host paths), `retire_container_via_dactyl_driver`, `build_sanitized_cleanup_receipt`, `sanitized_reclaim_summary`, `PropodusWorkspaceRetirementResolver`, and `submit_cloud_reclaim_receipt` targeting `propodus_workspace_retirement_get_v1` and `propodus_workspace_retirement_v1`.
- **Committed-base `[workspace]` config schema & capacity refusal diagnostics (`src/decapod/cli.rs::WorkspaceConfigSection`, `src/decapod/core/workspace_capacity.rs`, `docs/agent/config-schema.md`, `src/decapod/core/docs_cli.rs`, `#2319`)**: Exposes `min_free_bytes`, `soft_free_bytes`, `repo_budget_bytes`, `workstream_budget_bytes`, `max_concurrent_workspaces`, `isolation_mode` (`auto|linked_worktree|standalone_clone|reflink_clone|trusted_alternates|sparse_worktree`), `gc_debounce_seconds`, and `override_authority`, preserved across `decapod init` and enforced from `{base_commit}:.decapod/config.toml` with structured `WORKSPACE_DISK_POLICY_UNAVAILABLE`, `WORKSPACE_DISK_SPACE_UNAVAILABLE`, `WORKSPACE_DISK_SPACE_LOW`, and `WORKSPACE_CAPACITY_EXCEEDED` diagnostics (`reclaimable_bytes`, `live_bytes`, `uncertain_bytes`, `gc_outcome`, `gc_budget_exhausted`, `gc_evaluated_candidates`, `gc_remaining_candidates`, `gc_elapsed_ms`, `gc_reclaimed_count`, `gc_skipped_count`, `gc_skipped_reasons`, `gc_error`, `retry_disposition`, `retry_guidance`) plus `AdmissionGcOutcome`, `AdmissionRetryDisposition`, and testable `admit_new_workspace_with_gc`.

## Cloud custody drift diagnostics & counter regression contract (#2235, Darkmatter #54)

- **Diagnostic contract (`src/decapod/core/cloud_workspace.rs`)**: `CLOUD_CUSTODY_DRIFT` errors emitted by `custody_bind_or_reconcile` and `verify_live_cloud_authoring_binding` report the observed hosted `version` alongside both bound `native_task_version` and `task_revision`, and report live vs bound `(task_revision, fencing_generation)` on fence mismatch. No CLI flags, RPC schemas, or wire payload shapes change.
- **Regression coverage (`tests/unit/core/cloud_workspace_tests.rs`)**: `cloud_custody_keeps_native_task_version_distinct_from_task_revision` exercises first-bind (`native_task_version = 2`, `task_revision = 1`, `fencing_generation = 1`) across initial bind, Case 2 re-bind, and `verify_live_cloud_authoring_binding`, plus negative controls for native version drift (`hosted.version = 3`), server-rejected stale fences, and mismatched `custody_get` receipt counters.

## Legacy `repo.pr-readiness.v1` bootstrap diagnostics & Cloud device status interfaces (#2231, #2037)

- **Policy transition diagnostics (`src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_rules.rs`)**: Exposes `legacy_accepted_commands_digest(accepted_commands)` and surfaces the concrete `transition_id` in `decapod.policy.accepted_repository_contract` diagnostics when an accepted `repo.pr-readiness.v1` base lacks `proof.repository_contract`. Approval continues to flow exclusively through `DECAPOD_REPO_TRANSITION_APPROVAL`, `DECAPOD_REPO_TRANSITION_DECISION_ID`, or non-CI local `policy.db` approval for scope `repo.pr-readiness.v1`.
- **Cloud status, devices & container handoff interfaces (`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_workspace.rs`, `src/decapod/core/container_signer.rs`)**: `decapod cloud status`, `decapod cloud status --live`, `decapod cloud devices`, and `decapod cloud devices --live` preserve their existing JSON schemas (`decapod.cloud.session.v1`, `decapod.cloud.devices.v1`) while resolving strictly the single active routed `<org-uuid>/<project-uuid>` or slug scope. Container handoff adds optional `DECAPOD_CLOUD_REPOSITORY` (`CLOUD_REPOSITORY_ENV`) alongside `DECAPOD_CLOUD_PROJECT_ID` and carries `repository: Option<String>` on `CloudCustodyRecord` and `ContainerRelayRequest` (backwards-compatible `#[serde(default)]`); `verify_live_cloud_authoring_binding` and `verify_container_relay_authoring` expose the exact authoring verification boundaries.

## Headless session CLI/RPC and forge-independent delivery interfaces (#2216)

- **Session CLI (`src/decapod/cli.rs::SessionCommand`, `src/decapod/lib.rs`)**:
  - `decapod session acquire [--password-stdin | --password-file <PATH>] [--format text|json]`: emits structured JSON `{ status, agent_id, token, issued_at, expires_at, password_delivery }` (`"stdout" | "file" | "stdin"`) with zero plaintext password bytes in JSON output or `--password-file`/`--password-stdin` stdout.
  - `decapod session renew [--password-stdin] [--rotate [--password-file <PATH>]] [--format text|json]`: extends TTL (and optionally rotates token and secret atomically) for an already authenticated caller; rejects missing (`SESSION_REQUIRED`), expired (`SESSION_EXPIRED`), revoked (`SESSION_REVOKED`), or mismatched (`INVALID_SESSION`) credentials.
  - `DECAPOD_SESSION_NO_AUTO_ACQUIRE=1`: disables silent `auto_acquire_session_with_cache` across CLI and RPC entrypoints.
- **Session RPC (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**:
  - Registers `session.acquire` (`session_required = false`) and `session.renew` (`session_required = true`) with two-way `interop.drift.check` parity; rejects secret keys (`password`, `new_password`, `current_password`, `secret`) in CLI `--params` argv (requiring `decapod rpc --stdin`, `DECAPOD_SESSION_PASSWORD`, or `password_file`).
- **Delivery tier config & output schema (`src/decapod/cli.rs::RepoContext`, `src/decapod/core/workspace.rs`, `src/decapod/core/rpc.rs`)**:
  - `[repo]` adds optional `delivery_remote_url: Option<String>` and `allow_local_git_delivery_remote: bool` (default `false`), both validated against accepted base `.decapod/config.toml`.
  - `PublishResult`, `WorkspacePublishResult`, and `decapod validate --format json` expose `delivery_tier` (`"local_verified" | "git_published" | "forge_admitted"`), `git_published`, and `forge_admitted` (never setting `forge_admitted = true` or `pr_verified = true` for non-GitHub or bare Git remotes).
- **Conformance coverage (`tests/headless_forge_interop_2216.rs`)**: Black-box real-binary suite covering non-TTY `Stdio::null()` acquisition/renewal/rotation, `DECAPOD_SESSION_NO_AUTO_ACQUIRE=1`, argv secret refusal, `interop.drift.check`, Tier 1 `local_verified`, Tier 2 `git_published` failed-check -> repair -> pure-Git `workspace publish` without `gh` on `PATH`, and negative controls (unconfigured bare remote, candidate-only opt-in, diverged remote ref, stale accepted base).

## Managed resource claim diagnostics

A confirmed preflight blocker returns `SHARED_RESOURCE_OCCUPIED` through
the ordinary Cloud task claim. The diagnostic identifies the named resource
and current blocking task. Typed transport and authorization failures
follow their existing recovery paths.

## Test-only concurrency qualification interface (#2174)

- **Verification entrypoint**: `cargo test --test concurrency_state_machine_2174` runs both the pure-Rust bounded BFS/seeded-schedule state-machine qualification tests (`model_2174_clean_bounded_bfs_and_seeded_schedules_satisfy_all_five_invariants`, `model_2174_negative_controls_independently_catch_all_four_composed_races`) and the three deterministic Rust/SQLite production regressions (`prod_2174_ack_loss_same_request_id_dedupe_and_payload_mismatch_refusal`, `prod_2174_takeover_fences_stale_generation_while_preserving_receipt_readback`, `prod_2174_toctou_reclamation_preserves_active_and_reclaims_retired_isolated_clone`).
- **No runtime surface expansion**: Introduces no new CLI commands, RPC operations, configuration keys, background daemons, or external dependencies; exercises existing `decapod` CLI (`DECAPOD_GROUP_BROKER_REQUEST_ID`), `todo`, `workspace_lifecycle`, and `workspace::prune_workspaces_report` contracts directly.

## Bounded process streaming interfaces (`native_proof`)

`src/decapod/core/bounded_process.rs` adds `StreamLimits`, `StreamCapture`, and
`BoundedCommand::bounded_stream_stdout` for chunked stdout consumption with
bounded stderr capture and cancellation/timeout enforcement.
`src/decapod/core/native_proof.rs` exposes `Budget::git_stream_stdout` so
`prepare_snapshot()` streams Git blob payloads against `max_io_bytes` and
`max_snapshot_bytes` rather than failing on the 16 MiB `git_output_limit`. No
CLI, RPC, or external wire contract changes are introduced.

## Governed Local-to-Cloud Cutover and Cloud Orgs Seat Attribution Contracts (#2176)

- **Checkout-scoped Cloud cutover (`src/decapod/core/cloud_workspace.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/workspace_lifecycle.rs`, `src/decapod/core/todo.rs`)**: `resolve_cloud_config_root(main_root, checkout_root)` selects the worktree checkout when it declares `backend = "cloud"` while `main_root` remains `backend = "local"`. `committed_ref_is_cloud_project(main_root, base_ref)` detects committed Cloud base branches via `git show <base_ref>:.decapod/config.toml` so `decapod workspace ensure --branch ... --base <cloud-branch>` reserves machine-private Cloud lifecycle state (`workspace_lifecycle::reserve_with_backend(..., true)`), lists hosted tasks via `list_hosted_open_tasks_for_cloud_ref_blocking`, and binds hosted custody without opening `main_root/.decapod/data/decapod.db`.
- **Hosted `decapod cloud orgs` attribution (`src/decapod/core/cloud_admin.rs`)**: `cloud_orgs_payload` honors server-provided `paid_repo_seat_assigned` and `authorized_project_count` fields and attributes per-project authorization via `project_belongs_to_org` (`organization_id`, `cloud_org_id`, or `<org_id>/` / `<slug>/` owner-prefixed `project_id`) and `project_backend_authorization`, preventing false `org_admin_without_paid_seat: true` flags.

A committed Cloud workspace limit counts admitted Cloud worktrees using the canonical ledger. Capacity refusal returns `WORKSPACE_CAPACITY_EXCEEDED` with the active count and whether it invoked reclamation. Unknown per-project authorization preserves the existing fallback to server or derived counts.

## Nested checkout admission (#2122)

`infer orientation` and workspace-gated RPC calls use the same registered
checkout and authoring binding from its root or a child directory. A
separate nested Git checkout has its own admission decision.

## GitHub snapshot deadline recovery (#2091)

A GitHub Actions wait or artifact collection deadline can return
`SNAPSHOT_NOT_READY` with `agent_guidance.next_action = "resume_snapshot"`.
The CLI points to `snapshot-handoff.json` under `readiness.evidence_path`
when the saved private handoff still matches the snapshot. After confirming
the exact source and accepted target, resume with
`decapod validate --snapshot-resume <handoff>`. When the matching raw GitHub
archives are available, pass their directory with `--provider-artifacts`.
Resumed validation still authenticates the complete required provider evidence.

## Workspace filesystem floor (#2035)

The optional `workspace.min_free_bytes` sets a floor for newly created linked
worktrees. `WORKSPACE_DISK_SPACE_LOW` reports the measured and required bytes.
`WORKSPACE_DISK_SPACE_UNAVAILABLE` reports an unavailable measurement. An omitted
or zero floor leaves the check disabled.

## Integrated security CLI, RPC, orientation, and config contracts (#2145, #2031, #2032, #2047, #2578)

- **Live delegated ceiling in authoritative admission (`src/decapod/core/action_admission.rs`, `src/decapod/core/effective_grant.rs`, `#2578`, `#2145`)**:
  - `DelegationCeiling` adds `#[serde(default)] denied_write_subpaths: BTreeSet<String>` and `#[serde(default)] allowed_egress_hosts: Option<BTreeSet<String>>`.
  - `derive_kernel_boundary_policy` resolves live delegated task grants from canonical `decapod.db` and accepted repository policy via `effective_grant::resolve_live_delegation_ceiling_for_task`, populating `BoundaryPolicy.delegation_ceiling` for delegated tasks and returning `None` for ordinary non-delegated root tasks.
  - `admit_action` / `admit_action_authoritative` enforce `DelegationCeiling` before operator-override and allowlist checks, returning `AdmissionVerdict::Deny` with `AdmissionCauseCode::DelegationWideningDenied` on path widening, parent-denied subpaths, action-class widening, egress-host widening, expired/revoked delegation, custody rotation, or stale policy revision, while ignoring informational knowledge/recall/disclosure metadata for authority, custody, verification, and publication decisions.
- **CLI (`src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Adds `decapod init --security-profile <cooperative|host_mediated|oci_confined>` and `decapod action <matrix|status|audit|write|exec>`. `decapod action write` and `decapod action exec` execute the exact authoritative three-step kernel pipeline (`admit_action_authoritative` -> `execute_admitted_action_confined` -> `reconcile_action_effect_authoritative`) with governance-root session fallback across worktrees.
- **RPC & capabilities (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`)**: Exposes read-only `action.status` and `action.audit` alongside `action.matrix`, `action.admit`, `action.execute_confined`, and `action.reconcile`; registers all six operations in `static_capabilities()`, populates `ContextCapsule.security` in `agent.init` / `context.resolve`, attaches `OrientationPacket.security` in `infer orientation`, and keeps `docs/agent/{command-contracts,config-schema,api-index,payload-examples,error-recovery,state-model}.md` synchronized via `decapod docs build`.

The local action receipt payload may include `execution_ref` with
`schema_version = decapod.action.execution_ref.v1`. The reference carries
`org_id`, `repo_id`, `task_id`, `principal_id`, `operation_id`, `action_class`,
`admission_id`, `admitted_digest`, `witness_id`, `witness_digest`,
`receipt_digest` and `effect_digest` as strings. The integers `task_revision`,
`custody_generation` and `executed_at_epoch` (seconds) describe that
operation at execution. Consumers must verify the envelope and match the
stream, attempt ID, generation, admission and effect digests before following
the reference. Missing, older, rejected or contradictory observations cannot
supply a verified link. The envelope attempt ID denotes an operation within
a lease. One lease may span multiple operations.

Authoritative `action.admit` accepts an optional `assignment` object with
`assignment_id`, `base_commit`, `instruction_ref`, `instruction_version`
and `approval`. Both identifiers are 1–256 ASCII letters, digits or
`._:-`. The base is the exact accepted commit. The positive integer version
identifies the referenced document. The caller supplies the original words
as `request.stated_purpose`, within existing length and secret checks.
Version 1 permits exactly one repository-relative workspace write.

The subject is a compact UTF-8 JSON array in this order.

```text
["decapod.action-assignment.v1",assignment_id,org_id,repo_id,base_commit,task_id,task_revision,assignee_id,"workspace_write",canonical_target,instruction_ref,instruction_version,instruction_digest]
```

Use positive JSON integers for both revisions. All other values are strings.
`instruction_digest` is `sha256:` followed by lowercase hex over the exact
UTF-8 words. Set `transition_id` to lowercase SHA-256 hex of the subject
bytes and `operation_id` to `assignment-` followed by that ID.
The approval object contains `schema`, `key_id`, `transition_id`, `issued_at`,
`expires_at` and `signature`. The Ed25519 signature covers the compact JSON
array of the first five values in that order. Use schema
`decapod.action-assignment-approval.v1`, integer Unix seconds and hex
signature bytes. Signatures are valid from issuance until expiry, exclusive,
for at most 24 hours. A new nonce cannot reuse the same assignment.

The optional `execution_ref.assignment_ref` includes the subject schema as
`schema_version`, `transition_id`, `base_commit`, `instruction_digest`,
`instruction_version`, `key_id`, `issued_at`, `expires_at`,
`verification_key_digest` and `signature_digest`. The last two are prefixed
SHA-256 digests of decoded key and signature bytes. A claimed operation ID
on its own supplies no assignment evidence.

## Remote validation provider text (#2058)

The text output of `decapod validate` names the configured remote preflight
provider, GitHub Actions or Buildkite. A passing proof message identifies the
provider only after the accepted readiness policy and execution evidence pass.
An early refusal still reports its blocker and exits unsuccessfully.

## One-file checkpoint command (#2057)

`decapod govern artifacts checkpoint --trailer` prints a `Decapod-Checkpoint`
trailer for one staged material path. Attach it with Git's `--trailer` and use
the checkpoint summary as the commit subject. The usual cumulative checkpoint
covers commits that update the canonical journal and merges.

## Exact-commit TODO completion after lease expiry (#2065)

Use `decapod todo done --id <task> --validated --commit <candidate>` for
accepted previously validated source. A still-matching original owner can
complete after time-only expiry. The live completion path continues to apply
its current lease requirements.

## Selective GitHub Actions job names (#2063)

The proof controller expects the reviewed GitHub job name even when the matrix
contains inapplicable rows. The sole required `core-1` row in a three-row catalog
matches `Tests (core 1/3)`. A missing or ambiguous required job reports the exact
expected name in `SOURCE_EXECUTION_CUSTODY_BLOCKED`.

## Local exclusive TODO claim recovery (#2048)

A denied exclusive `decapod todo claim` against an already owned local task returns
`result.conflict_class = "exclusive_task"`, the task ID, task status, declared scope,
and incumbent owner. The `find_complementary_work` remediation tells agents to inspect
the incumbent's work and reuse a relevant unclaimed TODO when possible. A new linked
TODO should describe useful independent work within the same intent, with its scope,
dependencies, and proof requirements. Its claim goes through the normal custody check.
Advisory overlaps and shared resource conflicts retain their existing behavior.

`decapod rpc --op todo.claim --params '{"id":"<task-id>"}'` uses the authenticated
session actor and the exclusive claim path before workspace creation. Optional
fields are `lease_seconds` and `intent_anchor`. An exclusive or shared-resource claim conflict returns
`TASK_CLAIM_CONFLICT` with the canonical outcome at `error.details.claim`.
A conflict sets `retry_safe=false` and grants no automatic follow-up operation.

## Zero-Em-Dash & `no-ai-slop` Documentation Surface Contract (`docs/book/`, `tests/doc_alignment.rs`, `docs_01m8jh7yhrezrq7q`)

- **Public book title & landing headline (`docs/book/book.toml`, `docs/book/theme/index.hbs`, `docs/book/src/index.md`)**: `book.title = "Decapod Docs: Metacognition for AI Coding Agents"`; `additional_css` cache-busting query token advances to `?v=20261128-noslop`; `index.md` H1 renders `METACOGNITION FOR CODING AGENTS.`.
- **Rendered HTML & `llms.txt` cleanliness**: Rendered `mdbook build docs/book` + `assets/tools/docs_seo.py` output contains `0` em-dashes (`—`, `&mdash;`, `&#8212;`, `&#x2014;`) across all `.html` files and `llms.txt`, `0` prose `no-ai-slop` banned words (preserving exact CLI `decapod integration harness` and URI `decapod://harness/matrix` identifiers), and untruncated 110–158 char opening `<p>` descriptions across all updated chapters.
- **Doc alignment test (`tests/doc_alignment.rs`)**: Asserts `METACOGNITION FOR`, `!index.contains("HARNESS AI")`, and `!index.contains('—')` alongside existing MCP/A2A and hide-pricing invariants. Zero `src/` or `assets/tools/docs_seo.py` files modified.

## Public Documentation Shell Cross-Site Navigation Contract (`docs/book/theme/index.hbs`, `docs_01m8jh7yhrezrq7q`)

- **Top navigation (`.decapod-top-links`)**: Exposes `Home` (`https://decapodlabs.ai/`), `Docs` (`{{ path_to_root }}index.html`), `Proof` (`https://decapodlabs.ai/proof.html`), `Research` (`https://decapodlabs.ai/research/`), `Clack` (`https://decapodlabs.ai/clack/index.html`), and `GitHub ↗` (`https://github.com/DecapodLabs/decapod`).
- **Footer & Quick routes (`.decapod-footer-links`, `.decapod-rail-links`)**: Expose `Proof ↗` (`https://decapodlabs.ai/proof.html`), `Research ↗` (`https://decapodlabs.ai/research/`), `Trust ↗` (`https://decapodlabs.ai/trust/`), and `Admin ↗` (`https://decapodlabs.ai/admin`), with zero `https://decapodlabs.ai/writing/` or `https://decapodlabs.ai/pricing` links across `docs/book/`. Zero `src/`, `tests/`, or `assets/tools/docs_seo.py` files modified.

## Public Documentation Metacognition & SEO Metadata Contracts (`docs/book/`, `docs_01m8jb0etwq5bh1r`)

- **mdBook configuration & head metadata (`docs/book/book.toml`, `docs/book/theme/index.hbs`)**:
  - `book.title = "Decapod Docs — Metacognition for AI Coding Agents"`; sidebar subtitle displays `"Metacognitive kernel"`; `additional_css` cache-busting query token advances to `?v=20261128-metacog`.
  - `<head>` emits `<meta property="og:locale" content="en_US">`, `<meta property="og:image:width" content="1200">`, `<meta property="og:image:height" content="630">`, and `<link rel="alternate" type="text/plain" href="https://decapodlabs.ai/llms.txt" title="Decapod Labs LLM index">`, preserved by `assets/tools/docs_seo.py` alongside generated canonical/OG/Twitter/JSON-LD blocks.
- **Public landing & chapter discovery surfaces (`docs/book/src/{index,introduction,mental-model,quickstart,workflows/multi-agent}.md`, `docs/book/src/concepts/{convergence,agent-first,intent,constitution,proof,faq}.md`)**:
  - `index.md` exposes `.decapod-metacog-callout` (`#decapod-why-metacognition`) linking to `concepts/convergence.html` and `mental-model.html`; `concepts/faq.md` exposes `#what-does-metacognition-mean-in-decapod`; all 11 updated chapters emit complete 110–158 char first-`<p>` meta descriptions with zero truncation ellipsis.
  - Preserves all `tests/doc_alignment.rs` contracts (`HARNESS AI`, `quickstart.html`, `reference/cloud-projects.html`, `https://decapodlabs.ai/signup`, `https://decapodlabs.ai/admin`, MCP `adapter` / `adapter boundary` disclosures, zero `https://decapodlabs.ai/pricing` or `$50/contributor/repo/mo`). Zero `src/`, `tests/`, or `assets/tools/docs_seo.py` files modified.

## `#2007` Reconciled MCP/A2A Documentation, Embedded Agent Docs, and Grok Build Configuration Contracts (`docs/agent/`, `docs/book/`, `tests/doc_alignment.rs`)

- **Embedded agent MCP contract (`docs/agent/mcp.md`, `decapod docs ingest`)**: Documents `decapod mcp serve|schema|config`, `protocolVersion` values `["2025-03-26", "2024-11-05"]`, framing modes `auto`/`jsonl`/`content-length`, `262144`-byte request / `131072`-byte response defaults, all 6 typed tools (`decapod_interop_manifest`, `decapod_interop_negotiate`, `decapod_rules_taxonomy`, `decapod_overlap_classify`, `decapod_envelope_verify`, `decapod_governed_mutate`), all 4 redacted `decapod://` resources (`decapod://manifest`, `decapod://constitution/core/DECAPOD`, `decapod://rules/taxonomy`, `decapod://harness/matrix`), default read-only mode vs. guarded `--allow-mutations`, tamper-evident local handshake `identity_assertions`, and non-authoritative MCP discovery boundaries.
- **Human book & `llms.txt` discovery contracts (`docs/book/src/concepts/{mcp,interoperability,agent-first}.md`, `docs/book/src/reference/cli.md`, `docs/agent/llms.txt`)**: Adds `BYOA & Interoperability` to `docs/agent/llms.txt` (preserving 1:1 `# Decapod Agent Docs` parity with `api-index.md` and `README.md`), documents `decapod mcp` and `decapod a2a` in `cli.md`, contrasts bounded `decapod a2a card|handoff|serve|send` against a hosted A2A task server, and publishes version-qualified `grok 1.0.77` CLI setup/discovery/trust/disable/remove/rollback guidance with explicit fail-open hook warnings, observed `2025-11-25` protocol handshake mismatch disclosure, and `not_run` live host arm status.
- **Regression contract (`tests/doc_alignment.rs`)**: `test_mcp_docs_match_current_adapter_boundary` and `test_public_docs_do_not_overclaim_protocol_or_identity_boundaries` enforce live sync with `export_mcp_schema()` and `assets::get_embedded_doc("docs/agent/mcp.md")`, absence of stale pre-MCP/A2A denial copy, and retention of Grok Build, A2A, and identity-boundary disclosures. Runtime code under `src/` is untouched.

## `#1069` / `#1070` / `#1890` Native readiness observer CLI flags & carrier test interfaces
- **`tests/acceptance/native_readiness.py` CLI options (`docs/native-readiness-acceptance.md`)**:
  - `--forged-project <PATH>`: verifies non-zero rejection and absence of completion bundle on forged governance claims.
  - `--unavailable-external-project <PATH>`: verifies non-zero rejection and absence of external `observations.json` when remote CI is unavailable without local fallback.
  - `--target-moved-root <PATH> --target-moved-task-id <ID> --target-moved-commit <SHA>`: verifies `decapod todo done --validated --commit <SHA>` rejects stale historical readiness after accepted-target movement.
  - `--local-git-target`: verifies `canonical_local_target = true` local-git acceptance (`scope = "repository_local_git_readiness"`, `readiness.ready = true`, `readiness.proof_ready = true`, `publication_ready = false`).
- **Snapshot module & integration interfaces (`src/decapod/core/validation_runtime/snapshot/source_import.rs`, `tests/consumer_readiness.rs`)**:
  - `source_import::job_name` widened to `pub(super)` so `automatic_tests` derives canonical GitHub Actions job display names directly from reviewed workflow mappings.
  - `tests/consumer_readiness.rs::required_observed_path_rejects_forged_trajectory_and_unobserved_remote_carrier` covers `observed_path.required = true` rejection of forged `trajectory.checks` and `sections.observed_path`.

## `#1277` / `#880` TypeScript N-API cancellation, CLI fallback parity & Wave 8 pilot artifacts (`bindings/typescript/`, `docs/research/host-outcome-pilot/`)

- **`DecapodClient::evalPrompt` (`bindings/typescript/src/index.ts`)**: Both `native_napi` and `cli_process` carriers now return identical `EvalPromptResult` (`allowed: false`, `status: "block"`, `findings`, `action`) when given injection/exfiltration prompts, verified by `bindings/typescript/test/client.test.ts` (`8/8` pass) and `packages/pi-decapod/test/pi_extension.test.ts` (`5/5` pass), alongside `npm run bench` (`evalPrompt` `0.005ms` vs `9.733ms` = `1946.6x`; `rpc(schema.get)` `0.142ms` vs `8.645ms` = `60.9x`).
- **`execute_rpc_async` (`bindings/typescript/native/src/lib.rs`)**: Wires `AbortSignal::on_abort` into cooperative `AtomicBool` cancellation (`std::sync::atomic::Ordering::SeqCst`).
- **Wave 8 pilot observation artifacts (`docs/research/host-outcome-pilot/wave8-{input.json,comparison.json,host-activation-2026-11-27.md}`)**: Redacted flight-recorder inputs (`decapod.outcome-observations.v1`) and rendered comparison (`decapod.outcome-comparison.v1`) for `codex 0.172.0` and `antigravity 1.5.18`.

## Public Documentation Navigation & Cloud Route Contracts (`docs/book/`, `docs_01m8h2gp0mg0nnbj`)

- **Shell & page routes (`docs/book/theme/index.hbs`, `docs/book/src/index.md`)**:
  - Top navigation exposes `Home`, `Docs`, `Writing`, `Clack`, and `GitHub ↗` (no `Pricing` link); footer and right-rail Quick routes retain `Admin ↗` (`https://decapodlabs.ai/admin`), `Trust ↗`, and `Evaluation ↗` without `Pricing ↗`.
  - The `Decapod Cloud` offering card in `docs/book/src/index.md` displays badge `Team Workspace · Hosted custody` (preserving `.decapod-offering-badge.badge-cloud`), routes its primary CTA to `reference/cloud-projects.html` (`Cloud project docs →`), and retains secondary `Sign up ↗` (`https://decapodlabs.ai/signup`) and `Organization Admin ↗` (`https://decapodlabs.ai/admin`) links.
- **Guide & reference chapters (`docs/book/src/{quickstart.md,introduction.md,concepts/faq.md,reference/cloud-projects.md,reference/propodus.md,workflows/multi-agent.md}`)**: Contain zero `https://decapodlabs.ai/pricing` links and zero `$50/contributor/repo/mo` commercial claims while keeping factual `Cloud Signup`, `Organization Admin`, and `backend = "cloud"` runtime boundaries intact.
- **Regression contract (`tests/doc_alignment.rs::test_docs_landing_page_links_local_and_cloud_offerings`)**: Enforces absence of `https://decapodlabs.ai/pricing` and `$50/contributor/repo/mo` across `docs/book/theme/index.hbs`, `docs/book/src/index.md`, `quickstart.md`, `introduction.md`, `concepts/faq.md`, `reference/cloud-projects.md`, `reference/propodus.md`, and `workflows/multi-agent.md`, while preserving `https://decapodlabs.ai/signup`, `https://decapodlabs.ai/admin`, and CSS/layout class invariants. Runtime Rust CLI/RPC modules under `src/` are unchanged.

## `#1367` Cold Continuation CLI Inspection & Workunit Re-Checkpoint Contracts (`src/decapod/lib.rs`, `src/decapod/core/workunit.rs`)

- **Cold pre-handoff read-only CLI surfaces (`src/decapod/lib.rs`)**: `decapod govern plan status`, `decapod govern workunit {get, status, journal-status}`, `decapod govern trajectory {status, verify-resume}`, `decapod data broker {audit, verify}`, and dry-run `decapod data broker repair` execute read-only inside another actor's isolated worktree without returning `AUTHORING_CUSTODY_STALE`; all mutating `govern` and `data broker repair --apply` commands remain gated on active exclusive custody.
- **`checkpoint_workunit` drift transition (`src/decapod/core/workunit.rs`)**: Calling `decapod govern workunit checkpoint` on a previously bound, non-`Verified` workunit whose material, plan, or lease custody drifted strips stale `proof_results` and returns `resumable: true`, `proof_status: "not_proven"`; unbound legacy passing baselines continue to fail with `WORKUNIT_CHECKPOINT_REQUIRED`.

## `#1568` `data db` CLI & `data.database.*` RPC `--delegated-grant-id` & Cloud Guard Interfaces (`src/decapod/cli.rs`, `src/decapod/core/rpc.rs`, `src/decapod/core/db_maintenance.rs`, `docs/agent/command-contracts.md`)

- **CLI flags (`src/decapod/cli.rs`)**: Adds `--delegated-grant-id <ID>` (alias `--grant-id`) to `DatabaseCommand::{Capabilities, Verify, Backup, Recover}`, `DatabaseLockCommand::{Diagnose, Retry, ReleaseOwn}`, and `DatabaseMaintainCommand::{Inspect, Verify, LockInspect, WalCheckpoint, Backup, Recover}`.
- **RPC parameters & reports (`src/decapod/core/rpc.rs`, `src/decapod/core/db_maintenance.rs`)**: Adds optional `delegated_grant_id: Option<String>` across `Database{Capabilities, MaintainInspect, Verify, Backup, Recover, LockDiagnose, LockRetry, LockReleaseOwn, WalCheckpoint}Params`. `build_capabilities_report_with_cloud_authority` sets `"database": "cloud:propodus"` and emits `"cloud_authority": { principal_verified, effective_tier, delegated_grant_id, delegated_grant_resolved, resolution_error }` when `[repo].backend = "cloud"`.
- **Fail-closed backend boundary**: Calling SQLite-backed maintenance executors (`run_maintain_{inspect,verify,lock_diagnose,lock_release_own,wal_checkpoint,backup}`) on `[repo].backend = "cloud"` fails closed with `"CLOUD_LOCAL_SQLITE_UNSUPPORTED"` after admission, while `tests/cloud_wave_parity.rs::cli_and_rpc_db_maintenance_enforce_propodus_037_delegated_grants_end_to_end` verifies CLI and JSON-RPC end-to-end against loopback DPoP (`propodus_repository_access_v1` + `propodus_delegated_grants_v1`).

## Container Custody & Supabase 3-Mode Interface Contract (`#1379`, `#1378`, `#1369`)

- **`core::db::storage_health_preflight(store_root)`**: Rejects `#[cfg(unix)]` directories with `mode & 0o222 == 0` (`STORAGE_PREFLIGHT_FAILED: store root '...' has read-only mode (...); refuse write probe under privileged UID.`) before `detect_fs_type` (`UNSUPPORTED_FS_TYPES`: `nfs`, `nfs4`, `cifs`, `smbfs`, `9p`, `vboxsf`; permitting `virtiofs`/`fuse*`) and `write_probe`.
- **Supabase/PG17 Operational Interface (`docs/book/src/reference/supabase-validation.md`, `tests/supabase_service.rs`)**: Documents `direct :5432`, `Supavisor session pooler :5432`, and `Supavisor transaction pooler :6543` (`PGRST_DB_PREPARED_STATEMENTS=false`, transaction-local `set_config(..., true)`), plus `DECAPOD_NATIVE_PROJECT_FIXTURE` (`local_native_managed_project_contract` / `local_native_managed_project_revocation` updated for `#1896` seat-revocation statuses) and fail-closed `MANAGED_CLI_FIXTURE_UNAVAILABLE` hosted gating.

## `#1630` Storage contract manifest, SQLite trigger names & benchmark report schema (`src/decapod/core/storage_contracts.rs`, `src/decapod/core/houseboat.rs`, `docs/datastore-v2/`)

- **Rust & JSON contract surface (`core::storage_contracts`)**: Exports `FieldContractSpec`, `FIELD_CONTRACTS`, `field_contract_table()`, `postgres_check_constraint_sql(&FieldContractSpec)`, and `ensure_sqlite_write_boundary_triggers(&Connection)`; `contract_manifest()` adds `field_table` and `propodus_abi_v1_reconciliation`, synchronized with `docs/datastore-v2/logical_contract_v1.json` (`release: "0.169.1"`).
- **SQLite write-boundary trigger & proxy surface**: Installs idempotent triggers `trg_decapod_tasks_ins_contract`, `trg_decapod_tasks_upd_contract`, `trg_decapod_task_verification_ins_contract`, `trg_decapod_task_verification_upd_contract`, `trg_decapod_events_ins_contract`, and `trg_decapod_events_upd_contract` via `SELECT`-only schema inspection (`pragma_table_info(?1)` + `sqlite_schema`) and `storage_owner::permitted_create_trigger`, rejecting NUL (`0x00`) or over-limit UTF-8 writes with `STORAGE_CONTRACT_VIOLATION` while allowing unrelated-column updates on legacy oversized rows.
- **`StorageCompactionBenchmarkReport` additive metrics (`decapod houseboat storage-benchmark`)**: Adds `bytes_per_task_before`, `bytes_per_task_after_reclaim`, `p99_op_micros`, `cpu_user_micros`, `cpu_sys_micros`, `max_rss_bytes`, `components_stored`, `component_refs_stored`, `v1_uncompacted_baseline_bytes`, and `v1_to_v2_savings_bytes`; machine-readable `v0.169.1` suite stored at `docs/datastore-v2/dogfood-compaction-v0.169.1.json` and summarized in `docs/datastore-v2/compaction-benchmarks-v0.169.1.md`.

## Public Documentation Reading Shell and Onboarding Contracts (`#1977`, `#1978`, `#1995`)

- **Public documentation shell & accessibility interface (`docs/book/theme/index.hbs`, `docs/book/src/custom.css`)**:
  - Exposes calm single-row cross-site header navigation (`Home`, `Docs`, `Pricing`, `Writing`, `Clack`, `GitHub ↗`) using `https://decapodlabs.ai/*`, `<button type="button" class="menu-title decapod-docs-chip">` for mdBook's `book.js` scroll-to-top handler (`0` page-load JS errors), versioned `additional_css` links (`?v=20261128-docs-ia`) for cache-consistent delivery, a `⌘K`/`Ctrl+K` search trigger (`#search-toggle`), semantic vertical `<ul class="decapod-rail-list"><li><a>` lists for `#decapod-page-toc`, `#decapod-inline-toc-nav`, and `.decapod-rail-links` (with `aria-current="location"` synchronized on scroll and `hashchange` and `↗` reserved strictly for external destinations), zero `.decapod-sidebar-mobile-links` duplication in `#sidebar`, `<link rel="help" type="text/plain" href="{{ path_to_root }}llms.txt">`, local DOM-to-Markdown export (`#decapod-copy-agent-btn` / `window.__decapodBuildAgentMarkdown`), and progressive per-codeblock `.clip-button` controls emitting visible success (`"Copied"` / `"Copied Markdown"`) and failure (`"Copy unavailable"`) feedback in `aria-live="polite"` status regions without external font or analytics requests.
  - Enforces readable `>= 4.5:1` prose, link, table, button, `pre > code`, and highlight.js token contrast across all five mdBook themes (`light`, `rust`, `navy`, `coal`, `ayu`), `>= 16px` body text, and `>= 14px` UI/sidebar/TOC/table typography without horizontal overflow (`320px..1440px` plus `1.25×` enlarged text).
- **Onboarding & boundary contracts (`docs/book/src/index.md`, `docs/book/src/quickstart.md`, `docs/book/src/configuration.md`)**:
  - Satisfies `tests/doc_alignment.rs::test_docs_landing_page_links_local_and_cloud_offerings`, avoids unqualified timing claims in `quickstart.md`, leads with Homebrew (`brew install decapodlabs/tap/decapod`) while keeping Cargo (`cargo binstall decapod` vs `cargo install decapod --locked`) and Nix (`nix profile install github:DecapodLabs/decapod`) as secondary options, uses a short outcome-only coding-agent prompt (`Fix the failing retry-backoff test.`) paired with a visible proof summary, explains `[governance].main_merge` standing project delegation once in `configuration.md#standing-project-delegation` (preserving human PR review vs explicit opt-in merge distinction and labeling `#1981`/`#1982`/`#1983` target defaults as in-progress), preserves legacy Quickstart anchor IDs (`#1-installation-human` through `#8-checkpoints-validation-and-proof-agent-invoked`), and distinguishes exact-commit `decapod validate` gating (with stale-receipt invalidation on commit edits) from arbitrary semantic correctness.

## `#1809` Hosted Cloud lease fencing & candidate proof CLI/RPC contracts (`src/decapod/core/cloud_proof.rs`, `cloud_workspace.rs`, `dactyl_todo.rs`, `todo.rs`, `cli.rs`)

- **Cloud `todo` lease flags & parity matrix (`src/decapod/core/todo.rs`, `src/decapod/core/dactyl_todo.rs`, `src/decapod/core/cloud_parity_matrix.rs`)**:
  - `decapod todo add` / `claim` / `renew` / `heartbeat` / `release` / `yield` / `handoff`: rejects `--mode shared` (`CLOUD_CLAIM_MODE_UNSUPPORTED`), out-of-range `--lease-seconds` (`CLOUD_LEASE_TTL_INVALID`, `60..=86400`), and empty `resource:` `--scope` (`CLOUD_RESOURCE_SCOPE_INVALID`); forwards valid `mode`, `lease_ttl_seconds`, and `intent_anchor` into `DactylTodoStore::claim_task_with_options_blocking` and `check_shared_resources` (`SHARED_RESOURCE_OCCUPIED` on active cross-task conflict).
  - `cloud_parity_matrix::build_parity_matrix`: classifies `todo.lease.lifecycle` under `supported_logical_operations` and keeps `todo.claim.shared` in `unsupported_cloud_operations` (`never_falls_back_to_sqlite: true`).
- **`decapod cloud proof` subcommands (`src/decapod/cli.rs::CloudProofCommand`, `src/decapod/lib.rs::run_cloud_proof_command`)**:
  - `capture` (`--task`, `--artifact`, `--commit`), `verify` (`--task`, `--attestation`, `--fingerprint`, `--evidence-digest`, `--verifier-scope`, `--commit`), `admit` & `publish` (`--task`, `--attestation`, `--fingerprint`, `--accepted-commit`), `retire` (`--attestation`, `--fingerprint`, `--reason`), and `inspect` (`--attestation` / `--task`).
- **Proof-acceptance control operations (`propodus_proof_acceptance_v1` / `_get_v1`)**:
  - Additions: `custody_renew` (preserves `task_revision` & `fencing_generation` under active same-authority `heartbeat`), `custody_handoff` (`to_actor`, `expected_fencing_generation`, advances fence), `custody_release` (`yield_lease`, clears held resources & advances fence), and `resource_check` (`resources`, optional `exclude_task_id`).
- **Verification scope (`tests/cloud_lease_fencing_1809.rs`, `tests/unit/core/todo_tests.rs`)**: Verified against in-process stateful `MockProofServer` (`ProofControlTransport`) and local Git fixtures; live Postgres 17 execution depends on `DecapodLabs/propodus#283`.

## Opt-in A2A HTTP CLI & wire contracts (`#873`)

- **CLI (`src/decapod/cli.rs::A2aCommand`, `src/decapod/lib.rs::run_a2a_command`)**:
  - `decapod a2a serve`: Binds `127.0.0.1:0` (or explicit loopback/opt-in remote `--bind` with `--allow-remote`), reads Bearer token via `--token-stdin` / `--auth-token` / `DECAPOD_A2A_TOKEN`, prints a single readiness JSON object (`{"status":"listening","endpoint":"http://...","repository_id":"..."}`), and serves up to `--max-requests` requests against local git HEAD/base (`--dir`, `--repo-id`, `--base-sha`, `--owner-agent`, `--lease-generation`, `--receiver-agent`, `--now-epoch`).
  - `decapod a2a send`: Submits an `A2aHandoffEnvelope` (`--input` or `--json`) over `POST /a2a/v1/handoff` with `Idempotency-Key` (`--idempotency-key` or envelope `content_sha256`), printing `A2aHandoffHttpResult` and exiting non-zero when `accepted == false`.
- **HTTP routes & capability catalog (`src/decapod/core/interop.rs::transport:a2a`)**:
  - `GET /.well-known/agent.json` & `GET /a2a/v1/card` return `builtin_http_agent_card` (`transport_mode: "authenticated-http-loopback"`, `http_endpoint: Some(...)`).
  - `POST /a2a/v1/handoff` returns HTTP `200` (`accepted: true`) or `422` (`accepted: false`) with `imported_authority_granted: false` and `local_custody_modified: false`; `POST /a2a/v1/tasks/inspect` and `POST /a2a/v1/tasks/cancel` inspect or mark external handoff artifacts `Canceled` without mutating repository todo custody.
  - `interop.rs` `transport:a2a` adds `"cli:decapod a2a serve"` and `"cli:decapod a2a send"` while keeping `VerificationState::NotRun` until observed execution.

## Harness packaging CLI & compatibility matrix interfaces (`#875`)

- **New CLI subcommands (`src/decapod/cli.rs::HarnessCommand`, `src/decapod/lib.rs::run_harness_integration_command`)**:
  - `decapod integration harness status [--harness <H> | --all] [--dir <DIR>]`: Emits `Vec<HarnessStatusReport>` (`installed`, `disabled`, `version_skew`, `missing_binary`, `rollback_snapshot_available`, `status`).
  - `decapod integration harness update [--harness <H> | --all] [--executable <PATH>] [--min-version <VER>] [--dir <DIR>]`: Fails closed on `missing_binary` or `version_skew`, snapshots existing state, and merges updated harness packages.
  - `decapod integration harness rollback [--harness <H> | --all] [--dir <DIR>]`: Restores pre-install/pre-update config/skill/plugin bytes and deletes newly added files while preserving user settings.
- **Matrix fields (`HarnessCompatibilityRow`)**: Adds `pinned_host_version` and `update_rollback_supported` while keeping `live_host_verified: false`.

## `#1120`/`#1221`/`#1110`/`#1735` Cloud MCP, Integration & Dactyl Parity Contracts

- **`decapod mcp` / `decapod a2a` / `decapod integration {harness,preview,remove,restore}` on `backend = "cloud"` (`src/decapod/lib.rs::is_cloud_file_only_command`)**: Admitted without triggering `local_storage_startup` or creating `.decapod/data/decapod.db`.
- **`decapod_governed_mutate` Cloud boundary (`src/decapod/core/agent_interop/mcp.rs`, `src/decapod/core/cloud_parity_matrix.rs::is_cloud_unsupported_rpc_op`)**: Returns `cloud_backend_unavailable` (`isError: true`) when `McpServerConfig::cloud_backend` is true and `op` is listed in `unsupported_cloud_operations` (`store.upsert`, `store.query`, etc.).
- **`DactylTodoStore` Neon HTTP parity (`tests/cloud_dactyl_boundary.rs::dactyl_todo_store_neon_atomic_cas_and_event_ordering_without_local_sqlite`)**: Verifies opaque `StorageContext` forwarding, concurrent `claim_task` single-winner CAS, holder-only `release_task`/`complete_task`, atomic `tasks`+`events` ordering, and zero `.decapod/data/decapod.db` fallback.

## `#1886` Cloud workspace, policy approval, and container-relay contracts (`src/decapod/lib.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/cloud_workspace.rs`)

- **`decapod govern policy approve` on Cloud (`src/decapod/lib.rs::is_cloud_file_only_command`)**: Accepts `GovernCommand::Policy(_)` under `[repo].backend = "cloud"` and returns `DECAPOD_REPO_TRANSITION_DECISION_ID=<uuid>` backed by `propodus_governance_v1` without falling back to `.decapod/data/decapod.db`.
- **`decapod workspace ensure` Cloud invariants (`src/decapod/core/workspace.rs`, `src/decapod/core/cloud_workspace.rs`)**:
  - Fails closed with `TODO_CUSTODY_REQUIRED` when `--branch` encodes a task ID not present in the caller's hosted claims.
  - Fails closed with `WORKSPACE_DESTINATION_MISMATCH` when `--branch` differs from the current isolated worktree branch.
  - Succeeds inside an active Cloud container relay (`DECAPOD_CONTAINER=1` + `DECAPOD_CLOUD_CONTAINER_RELAY=1` + `DECAPOD_CONTAINER_SIGNER_SOCKET`) for `workspace ensure --container` and `validate` without host credentials or launching a nested container.

## Section 10 write-admission contracts, dogfood snapshot benchmark CLI, and fail-closed Cloud surfaces (`#1630`, `#1933`–`#1936`, `#1110`, `#1118`, `#1120`, `#1132`, `#1220`, `#1221`, `#1369`, `#1378`)

- **`core::storage_contracts` plugin admission & manifest exports**:
  - Exports `MAX_EVIDENCE_REFS_PER_RECORD` (`128`), `validate_knowledge_write`, `validate_knowledge_promotion`, `validate_federation_node_write`, `validate_federation_edge_write`, `validate_health_claim_write`, `validate_health_proof_write`, `validate_decide_session_write`, `validate_decide_record_write`, `validate_cron_write`, `validate_reflex_write`, `validate_feedback_write`, `validate_archive_write`, `validate_aptitude_pattern_write`, `validate_aptitude_observation_write`, and `validate_lcm_ingest_write`.
  - `contract_manifest()` includes `collection_bounds.evidence_refs_per_record` and `sql_boundary_parity`, matched byte-for-byte by `docs/datastore-v2/logical_contract_v1.json` (`tests/datastore_contract.rs`).
- **Dogfood snapshot benchmark CLI (`decapod houseboat storage-snapshot-benchmark`)**:
  - Added `HouseboatCommand::StorageSnapshotBenchmark { --source-data <PATH>, --scope <LABEL> }` emitting `SnapshotCompactionBenchmarkReport` (`decapod.snapshot-compaction-benchmark.v1`) with read-only `DactylBridge::backup`, before/after byte snapshots, explicit `VACUUM` reclaim delta, pre/post reconstruction timings, `lossless_verified`, `todo_stream_parity`, and `task_journal_parity`.
- **Cloud parity matrix & fail-closed RPC interfaces (`src/decapod/core/cloud_parity_matrix.rs`, `src/decapod/lib.rs`)**:
  - `unsupported_cloud_operations` explicitly classifies `knowledge.store`, `federation.store`, `decide.store`, `health.store`, `aptitude.store`, `archive.store`, `feedback.store`, `cron.store`, `reflex.store`, `lcm.store`, `primitives.store`, `map.store`, `policy.store`, `data.broker`, `data.compact`, `store.upsert`, and `store.query` (`never_falls_back_to_sqlite: true`).
  - `decapod rpc --stdin` routes through `is_cloud_file_only_command(&cli.command, predecoded_rpc_request.as_ref())` and `handle_store_upsert`/`handle_store_query` fail closed via `cloud_backend::unavailable_error()` when `cloud_workspace::is_cloud_project(ctx.project_root)`.

## `#1948` Agent-facing failure recovery envelope & projection contracts (`src/decapod/core/rpc.rs`, `src/decapod/core/projection.rs`, `src/decapod/core/agent_interop/mcp.rs`)

- **`RpcResponse` failure fields (`core::rpc::error_response`, `core::rpc::derive_failure_recovery`)**:
  - `context_capsule`: populated with up to 3 mandate `DocFragment`s, bounded redacted `spec` summary, and `standards` (`failure_class`, `recovery_mode`, `retry_safe`, `authority_required`, `readback_required`, `evidence_required`).
  - `blocked_by`: preserves explicit caller `Blocker` or derives typed `Blocker { kind, message, resolve_hint }` (`ProtectedBranch`, `WorkspaceRequired`, `Unauthorized`, `MissingProof`, `Conflict`, `ValidationFailed`, `MissingAnswer`).
  - `allowed_next_ops`: ordered lawful recovery ops (`workspace.status`/`workspace.ensure` for custody, `schema.get` for invalid `store.*` entity, `observe.validation_plan`/`specs.refresh`/`validate.run` for repairable proof, readback-only `cloud.orgs`/`store.query`/`observe.timeline` for unknown outcomes), and empty `[]` for `authority_required` and `unsupported_no_recovery` (`unknown_op`).
  - `error.details`: embeds `{ failure_class, recovery_mode, retry_safe, authority_required, readback_required, evidence_required }` (merged with `CloudAuthDiagnostic` on Cloud Admin errors).
- **Projection & MCP/HTTP alignment**: `ToolOperationProjection` (`core::projection`) adds optional `context_capsule` and `error.details`; `decapod_governed_mutate` denials (`core::agent_interop::mcp`) and `http_transport::error_code_json` emit `failure_class`, `recovery_mode`, `blocked_by`, `allowed_next_ops`, and `context_capsule`.
- **Verification (`tests/agent_rpc_suite.rs`, `tests/unit/core/projection_tests.rs`, `src/decapod/core/rpc.rs`)**: Actual-binary tests exercise `unknown_op`, `protected_branch`, `constitutional_awareness_required`, `invalid_entity` -> `schema.get` -> `store.upsert` repair, `interop.project` agreement, trace retention, and secret redaction.

## `#1896` Automatic Cloud project reconciliation, commercial disposition diagnostics, and `dactyl-db 0.21.0` contracts (`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_project.rs`, `src/decapod/core/error.rs`)

- **`CloudAuthErrorCode` (`src/decapod/core/error.rs`)**: Adds `SignupRequired` (`"signup_required"`), `RepositoryCapacityExhausted` (`"repository_capacity_exhausted"`), `RepositoryReservationExhausted` (`"repository_reservation_exhausted"`), `ReservationAvailableForBinding` (`"reservation_available_for_binding"`), `RepositoryNotApproved` (`"repository_not_approved"`), `SeatAvailableForAssignment` (`"seat_available_for_assignment"`), and `RepositoryAccessDenied` (`"repository_access_denied"`).
- **`cloud_project::route` (`src/decapod/core/cloud_project.rs`, `docs/book/src/reference/cloud-projects.md`)**: Automatically reconciles an unambiguous originating repository via `AccountOperation::Status` (`route_from_status`) and `reconcile_originating_repository` after `decapod cloud login` without requiring manual `decapod cloud projects` / `decapod cloud project use` unless disambiguating multiple org/project bindings.
- **`transport_error_for_operation` & `admin_transport_error` (`src/decapod/core/cloud_client.rs`, `dactyl-db = "=0.21.0"`)**: Maps `DactylError::operational_disposition(OperationKind)` (`OperationalAction::{Retry, InspectAndDecide, Reconcile, Stop}`), surfacing `OutcomeUnknown` on `Reconcile` (plus non-`NotAttempted` uncoded admin-mutation transport faults), `Offline`/`ProviderUnavailable` with `retry_after_seconds` on `Retry`, `ActionRequired/Conflict` on `InspectAndDecide`, `PendingFulfillment` on `order_pending`, and admin-contact guidance without purchase CTAs when `admin_contact_required == Some(true)`.

# Interfaces

## Unified Documentation Portal Manifest (`docs/docs.json`, `#2618`)

- **`docs/docs.json` (`schema_version: "1.0.0"`, `route_base: "/docs/decapod/"`):** Indexes Decapod's repository-owned mdBook Markdown sources under `docs/book/src/` across 31 product documentation chapters for reproducible publication at `https://decapodlabs.ai/docs/decapod/` by `DecapodLabs/decapodlabs.github.io` (`scripts/build-docs.ts`). Strictly excludes `.decapod/managed/specs/` (engineering/governance specs) from user-facing documentation navigation.

## Batch custody transport, unbundled CI test targets & next-hop workflow admission (`#1400`, `#1573`, `#1672` Hop 1)

- **`snapshot_provider::Runner::execute_batch` & `GithubWorkflowInventory::download_artifacts_batch`**:
  - `Runner::execute_batch(&mut self, commands: &[&CommandSpec], budget: &Budget<'_>) -> Vec<Result<Reply>>` executes independent `CommandSpec` requests (up to `6` concurrent subprocesses in `OfficialCli::execute_batch`), returning results aligned 1:1 with `commands`.
  - `GithubWorkflowInventory::download_artifacts_batch(&self, runner: &mut impl Runner, root: &Path, names: &[&str], budget: &Budget<'_>) -> Vec<DownloadedArtifactOutcome>` batches artifact ZIP fetches while preserving order and returning per-item `Ok(None)`, `Ok(Some(...))`, or `Err(...)`.
- **`source_ci_profile` & Bazel CLI/core shard inventory (`assets/tools/source_ci_profile.rs`, `.config/build/decapod.BUILD.bzl`)**:
  - `cli_test_inputs` includes `tests/effective_grant_cli_contracts.rs` and `tests/entrypoint_validation_contracts.rs`; `selective-cli-1..3` now cover all `10` standalone CLI targets (`//:cli_contract_enforcement`; `//:entrypoint_correctness`, `//:entrypoint_validation_contracts`, `//:infer_precision`, `//:init_ci_scaffolding`, `//:init_config_behavior`; `//:cli_contracts`, `//:effective_grant_cli_contracts`, `//:consumer_readiness`, `//:sqlite_maintenance`) without `--test-threads=1`.
  - `selective-core-1` (`!core_full`) runs `//:entrypoint_correctness`, `//:entrypoint_validation_contracts`, and `//:infer_precision`; `selective-core-1..3` (`core_full`) retain all `11` core targets without duplicate `//:group_broker --exact` passes.
  - `tests/entrypoint_validation_contracts.rs` carries `timeout = "long"` in `.config/build/decapod.BUILD.bzl`; `"exclusive"` is restricted to `tests/group_broker.rs` and `tests/validate_termination.rs`.
- **`readiness_profile::reviewed_next_hop_workflow_digests` & `is_reviewed_workflow_digest`**:
  - Exports the exact next-hop `.github/workflows/release.yml` SHA-256 (`sha256:6cb40c461a58e84aa507fad13fe328d91ecb49dfca36ce4759809691f11c9310`) evaluated alongside `reviewed_workflow_digests()` in `required_source_catalog_with_executor` and `init_reconciliation::reconcile`.

## Recovery workflow documentation & end-to-end verification surfaces (`#1956`, `#1957`)

- **Embedded agent documentation (`docs/agent/error-recovery.md`, `docs/agent/state-model.md`)**:
  - Adds `#### Terminal reflection (REFLECTION_BLOCKED) with uncommitted governed work` and `#### Completed machine-only operational tasks without a repository artifact` to embedded `decapod docs ingest` guidance, matching CLI behavior for `govern artifacts checkpoint`, `govern artifacts begin-pr`, `govern plan check-execute`, `workspace ensure`, `govern policy grant --command task.archive`, and `todo archive`.
- **Real-binary integration suite (`tests/recovery_workflows_1956_1957.rs`)**:
  - `issue_1956_terminal_reflection_uncommitted_recovery_preserves_budget_and_honors_authority` and `issue_1957_machine_only_completed_task_preserves_unverified_history_while_unblocking_code_candidate` execute `CARGO_BIN_EXE_decapod` end-to-end against isolated git repositories and SQLite control planes.

## Section 9 collector & Cloud approval interfaces (`#1400`, `#1573`, `#1833`)

- **`GithubWorkflowInventory::artifact_snapshot` & `download_artifact` (`src/decapod/core/snapshot_provider/github_artifacts.rs`)**: Exposes `(artifact_id, sha256_digest, size_in_bytes)` snapshot validation and inventory-authenticated ZIP download without changing `github::download` semantics.
- **`ApprovalInput::cloud_decision` (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/repository_profile.rs`)**: Evaluates `DECAPOD_REPO_TRANSITION_DECISION_ID` via `verify_cloud` across both local and `ci_local` transitions when `cloud_backend` is configured, surfacing `CLOUD_POLICY_APPROVAL_DECISION_ID_INVALID` on non-UTF-8 values and `CLOUD_POLICY_APPROVAL_DECISION_UNAVAILABLE` / `CLOUD_POLICY_APPROVAL_UNSUPPORTED` on missing or unverified remote authority.

## Section 11 knowledge CLI/RPC, constitution admission errors, and Cloud delegated-grant fields (#657, #1774, #1568)

- **`decapod data knowledge add` & `store.upsert` supersession parameters (`src/decapod/cli.rs::KnowledgeCommand::Add`, `src/decapod/lib.rs`, `src/decapod/plugins/knowledge.rs`)**:
  - CLI adds `--merge-key <KEY>`, `--on-conflict merge|supersede|reject` (default `"merge"`), `--supersedes <ID>`, and `--scope <SCOPE>` (default `"root"`), mirrored in `knowledge::schema()` and `handle_store_upsert`'s `supersedes_id` payload field.
  - `KnowledgeContext` surfaces `"negative_retrieval_bias"` in `excluded` for entries rejected by sustained negative feedback (`hurt >= 2 && hurt > helped`), alongside `"malformed_provenance"` for invalid `url:` / `file:` provenance.
- **Constitution build-time admission diagnostics (`assets/build/constitution_admission.rs`)**:
  - `CONSTITUTION_AUTHORITY_REVIEW` fires on `"advisory"` non-`BINDING_NODES` carrying `authority_review`; `CONSTITUTION_UNSUPPORTED_ENFORCEMENT` fires on `sections.enforcement` or `sections.claims`; `CONSTITUTION_BINDING_CONTROL_REMOVED` fires if `core/SPECS.sections.apply` drops the `"admission registry"` + `"advisory"` guard.
- **Cloud `propodus_delegated_grants_v1` `get_grant` response interface (`src/decapod/core/db_maintenance.rs::parse_cloud_delegated_grant_status`)**:
  - Consumes Propodus `037` `get_grant` fields (`expires_at` RFC3339 timestamp when `expired` bool is omitted, `policy_digest` fallback for `grant_policy_digest`) while continuing to require non-zero matching `revocation_generation`, `policy_generation`, and `session_generation` in `evaluate_cloud_capability_with_delegated_grant`.

## Decapod Cloud documentation links & styling classes (`docs/book/`, `docs_01m8bj4zfm0sm21e`)

- **External documentation navigation URLs**:
  - Pricing & Local/Cloud comparison: `https://decapodlabs.ai/pricing`
  - Organization Admin (subscriptions, repository enrollment, seat assignments, teammate access policies, billing): `https://decapodlabs.ai/admin`
  - Brand & static media origin: `https://decapodlabs.ai/` and `https://decapodlabs.ai/assets/*`
- **CSS & shell surface classes (`docs/book/src/custom.css`, `docs/book/theme/index.hbs`, `docs/book/src/index.md`)**:
  - `.decapod-offering-badge.badge-cloud`: coral/espresso pill badge for the live Decapod Cloud offering card.
  - `.decapod-offering-actions`: wrapping flex container for primary Pricing and secondary Admin action links inside `.decapod-offering-card`.
  - `.decapod-top-links`, `.decapod-footer-links`, `.decapod-rail-links`: carry concise `Pricing` and `Admin` entries across the mdBook shell.
- **Runtime CLI boundary**: Unchanged; `repo.backend = "local" | "cloud"` remains logical selection only in `.decapod/config.toml`, with no local price tables, access rosters, or billing authority stored in Git.
- **Alignment regression (`tests/doc_alignment.rs`)**: `test_docs_landing_page_links_local_and_cloud_offerings` asserts live `decapodlabs.ai/pricing` and `decapodlabs.ai/admin` links, `.decapod-offering-badge.badge-cloud`, `.decapod-offering-actions`, and absence of stale `decapodlabs.github.io` / `offerings.html` / `"Coming soon"` copy.

## Public documentation discovery (`docs/book/`, `assets/tools/docs_seo.py`, `assets/tools/source_ci/docs-build.sh`)

The public mdBook remains a documentation build owned by this repository and is
served under `https://decapodlabs.ai/decapod/`. The existing `docs-build` source-CI
check runs via `workflow_owned::script` (`assets/tools/source_ci/docs-build.sh`),
which invokes mdBook 0.4.40 and then the standard-library Python postprocessor
`assets/tools/docs_seo.py`. Both helpers are included in
`source_ci_workflow_owned::SOURCES` (chained into `source_ci_custody::profile_sources()`
and `readiness_profile::definition_files()`) so their bytes participate in the
reviewed source-CI closure and digest; they create no independent proof authority.
`source_ci_custody::required_artifact_paths` requires `docs/book/book/index.html`,
`docs/book/book/sitemap.xml`, and `docs/book/book/llms.txt`.

The postprocessor derives canonical URLs from rendered `.html` paths, maps the
book's `index.html` to `/decapod/`, and extracts short descriptions from chapter
paragraphs with the configured book description as a fallback. It emits matching
Open Graph and Twitter metadata plus factual CollectionPage/TechArticle JSON-LD,
without changing chapter bodies or inventing ratings, publication dates, or
product guarantees. Repeated processing preserves the same output bytes.

The same public-page inventory produces `/decapod/sitemap.xml` and
`/decapod/llms.txt`; the shared theme links the agent index from the head and
footer. Print, not-found, redirect, explicitly noindex, and private-root pages
are excluded from both indexes and receive noindex metadata while retaining
existing robots restrictions. These files support public discovery, not
authentication or agent authorization. The source-relative
`docs/agent/llms.txt` remains the separate repository agent-docs contract.

This build step performs no network calls and needs only Python's standard
library. The existing native docs deployment publishes its output. A successful
standalone metadata check is not Decapod validation, a runtime proof, or PR
publication readiness; the configured exact-candidate checks still govern release.

## Source-CI `profile::selected` shard invariant (`assets/tools/source_ci_profile.rs`)

- **`profile::selected` (`Selection::Core`)**: For every non-`workflow_owned::artifact_worker` check, `selected(check, &paths, false)` now guarantees `!commands(check, &paths).unwrap().is_empty()`, including PRs touching `src/decapod/core/*` outside `core_full(paths)` where `.github/workflows/ci.yml` (`test-core`) invokes `candidate-source-ci-profile` for `selective-core-2` and `selective-core-3`.

## Section 12 Harness CLI, Library Seam, N-API Addon, Pi Hook API & `Arm::Static` Outcome Schema (#875, #1277, #1095)

- **Harness packaging CLI (`src/decapod/cli.rs::IntegrationCommand::Harness`)**:
  - `decapod integration harness matrix [--format json|text]`
  - `decapod integration harness generate --harness <id> [--executable <path>] [--root <dir>] [--min-version <semver>] [--format json|text]`
  - `decapod integration harness install (--harness <id> | --all) [--executable <path>] [--root <dir>] [--min-version <semver>] [--format json|text]`
  - `decapod integration harness remove (--harness <id> | --all) [--root <dir>] [--format json|text]`
  - Valid `<id>` values (`HarnessId::parse`): `codex`, `claude_code` (`claude`), `antigravity`, `opencode`, `grok_build` (`grok`), `pi`.
- **Rust library & N-API exports (`src/decapod/lib.rs`, `bindings/typescript/native/src/lib.rs`, `bindings/typescript/src/index.ts`, `packages/pi-decapod/src/index.ts`)**:
  - Rust: `LibraryRpcRequest`, `execute_library_rpc`, `evaluate_prompt_library`, `validate_darkmatter_snapshot_library`, `library_version`.
  - N-API (`decapod-napi`): `kernelVersion()`, `evalPrompt(prompt)`, `validateDarkmatterSnapshotJson(json)`, `harnessCompatibilityMatrixJson()`, `generateHarnessPackageJson(...)`, `executeRpcSync(...)`, `executeRpcAsync(..., signal?)`, `cancelFlagSmokeTest()`.
  - `@decapodlabs/decapod-client`: `resolveDefaultNativeAddonPath()`, `DecapodClientOptions::{nativeAddonPath, preferNative}`, `TransportMetadata.kind` (`"native_napi" | "cli_process"`).
  - `@decapodlabs/pi-decapod`: `PiHostEventApi`, `registerPiDecapodHooks(pi, options)`.
- **3-arm outcome schema (`src/decapod/core/flight_recorder/outcomes.rs`)**:
  - `Arm` accepts `"baseline"`, `"governed"`, and `"static"`; `decapod trace flight-recorder compare` requires `3` distinct arms per `pair_id` when any `"static"` run is present and allows `harmful_context_rate` only when `context_delivery.value == Some(true)`.

## Source-CI `executor_contract::capture` `.sh` mode contract (`src/decapod/core/validation_runtime/executor_contract.rs`)

- **`executor_contract::capture`**: Admits `100644` and `100755` Git blob modes for `.sh` scripts in `profile::definition_files()` (such as `assets/tools/source_ci/pre-build-validate.sh` and `assets/tools/source_ci/shard-status.sh`), while rejecting `100755` on non-`.sh` definition files and rejecting symlinks (`120000`) with `PlanningFailure::ControllerContractUnsupported`.
- **`verify_accepted_transition` (`qualifies_stale_accepted_base_inventory_reconciliation`)**: Admits `repo.pr-readiness.v1` transitions with a stale `accepted_base` `reviewed_sources_digest` strictly when commands and `reviewed_commands_digest` are preserved verbatim, both `base_tree` and `head_tree` inventory digests match `candidate_sources_digest`, and `changed_paths` is empty (`[]`).

## `#1949` `repo.pr-readiness.v1` transition error & untruncated `validate` text surface (`src/decapod/core/repository_profile.rs`, `src/decapod/core/validate.rs`)

- **Transition error format (`verify_accepted_transition`)**: `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` reports `transition_id=<64-hex>`, `scope=repo.pr-readiness.v1`, `base`, `head`, `sources: <old> -> <new>`, `commands: <old> -> <new>`, `changed_paths=[...]`, and PR review / `DECAPOD_REPO_TRANSITION_APPROVAL` / `DECAPOD_REPO_TRANSITION_DECISION_ID` guidance without emitting manual `decapod govern policy approve` CLI instructions.
- **Untruncated CLI text rendering (`validate::render_validation_report`)**: Emits `transition <full failure>` lines via `untruncated_policy_transition_failures` in both default text and `-v` outputs so `transition_id`, digests, and `changed_paths` are never clipped by `compact_line` or `preview_messages`.

## Dactyl `0.19.1` crate policy & Bazel lockfile interface (`Cargo.toml`, `Cargo.lock`, `MODULE.bazel.lock`, `tests/release_dependency_policy.rs`)

- **Registry pin & checksum policy**: `Cargo.toml` pins `dactyl-db = { version = "=0.19.1", features = ["sqlite", "neon"] }` with `supabase-cloud = ["dactyl-db/supabase"]`; `tests/release_dependency_policy.rs` verifies the exact crates.io release version, SHA-256 checksum, and `quinn-proto`/`quinn-udp`/`rustix` security floors across both Cargo and Bazel lockfiles (`//:cargo_inputs_policy`).

## Bounded diagnostic telemetry API, extended `ExecutionTelemetryProjection`, and `--device-id` CLI contract (#1095, #1938)

- **Core diagnostic telemetry (`src/decapod/core/telemetry.rs`)**:
  - Exposes `TelemetryRingBuffer`, `TelemetryRetentionPolicy` (including `allow_identifier_observation: bool`, default `false`), `RawDiagnosticSample`, `SanitizedTelemetrySample`, `DiagnosticTelemetryReport` (`decapod.diagnostic-telemetry.v1`), `DiagnosticTimeBucket`, `LatencyQuantilesUs`, `WorkloadSizeMetrics`, `ProofFreshness` / `ProofFreshnessCounts`, `DiagnosticOutcome` / `DiagnosticOutcomeCounts`, `TelemetryBoundAccounting`, `compute_latency_quantiles_us`, `sanitize_telemetry_text`, `anonymize_identifier_with_salt`, and `collect_workspace_diagnostic_telemetry`.
- **Extended `observe.telemetry` projection (`src/decapod/core/observability_projections/telemetry.rs`)**:
  - Extends `TelemetryEventSample` with optional `queue_wait_us`, `execution_us`, `lock_wait_us`, and `proof_freshness` (`#[serde(default)]`) and adds `operational_diagnostics: DiagnosticTelemetryReport` to `ExecutionTelemetryProjection` without breaking `decapod observe telemetry`, RPC `observe.telemetry`, or HTTP `GET /observe/v1/telemetry`.
- **`decapod cloud revoke --device-id` (`src/decapod/cli.rs::CloudCommand::Revoke`)**:
  - Marks `device_id` with `#[clap(long, allow_hyphen_values = true)]` so RFC 7638 base64url JWK thumbprints starting with `'-'` parse as values rather than unknown options.

## Wave 3 derived replay, compaction pagination, and knowledge firewall contracts (#1936, #1630, #657)

- **Derived data & replay documentation (`docs/derived-data-and-replay.md`)**: Documents the 13 canonical `events::STREAMS`, derived task/workunit/knowledge/proof surfaces, composite `(seq, event_id)` cursor rules, duplicate/gap/uncheckpointed-suffix handling, snapshot watermarks, and immutable-proof vs. sensitive-payload retention tradeoffs.
- **Compaction dry-run & multi-stream inventory (`src/decapod/core/storage_compaction.rs`)**: `DataCompactionReport::components_collected` in `compact_datastore_lossless(..., dry_run = true, ...)` now reports candidate `unreferenced_components` consistently with `events_compacted` and `prompts_deduplicated`.
- **Knowledge retrieval & promotion firewall (`src/decapod/plugins/knowledge.rs`)**:
  - `KnowledgeContext::excluded` adds `"malformed_provenance"` for stored records whose provenance fails `is_valid_provenance` (scheme syntax or `file:` path traversal checks), preserving `"source_unavailable"` for syntactically valid missing `file:` targets.
  - `record_promotion_event` and `add_scoped_knowledge` (for `procedural/` IDs) emit `ValidationError("PROMOTION_FIREWALL_BLOCKED: ...")` when `source_entry_id` exists in `knowledge` with `status != "active"` or expired `expires_ts`.
- **Verification wiring (`tests/derived_replay_1936.rs`, `tests/core/core.rs`, `.config/build/decapod.BUILD.bzl`)**: Registers 11 integration tests across both standalone `derived_replay_1936` and `core_tests`.

## Lease renewal custody checks, crash boundaries, and fencing verification surfaces (#1892, #1935, #1934, #1763)

- **Custody & binding interfaces (`src/decapod/core/todo.rs`, `src/decapod/core/task_journal.rs`, `src/decapod/core/validation_history.rs`)**:
  - `HistoricalTaskBinding::same_custody_authority(&self, other: &Self) -> bool` compares durable custody identity (`task_id`, `revision`, `status`, `contract_digest`, `assignee`, `lease_generation`) independently of `checkpoint_digest` so active same-generation `todo.heartbeat` updates do not falsify pre-captured validation bindings.
  - `todo::{capture_validation_binding_at, check_validation_binding_at_on_conn, heartbeat_claim_lease_at}` accept explicit injected RFC3339 timestamps for deterministic lease expiry and heartbeat boundary testing without mutating wall clocks.
  - `validation_history::ValidationBinding::matches_custody_authority(&self, current: &Self, include_workunit: bool) -> bool` and `verify_task_binding_current` align `finish_archive`, `PublicationReadiness::verify_current`, `lookup_current_workunit`, and `current_workunit_proof` with active same-generation renewals while continuing to reject custody rotation, expiry, release, or contract drift.
  - Expired Local session files are removed. A current session for the same checkout, actor, and backend preserves task custody. When the last session expires in a registered managed linked checkout, cleanup releases only task custody bound to that checkout, actor, repository, and lease generation. Main-checkout expiry and explicit session release apply repository-wide custody cleanup.
  - Local task-bound validation emits `VALIDATION_SESSION_TTL_LOW` on stderr when the session for the current checkout ends before the validation budget. The advisory reports remaining session time separately from the task lease and preserves the existing custody checks.
- **Durability & fencing reference and integration modules (`docs/durability-and-fencing.md`, `tests/lease_fencing_consistency_1935.rs`, `tests/crash_durability_1934.rs`)**:
  - Exposed in `tests/core/core.rs` (`core_tests`) and standalone integration test targets in `.config/build/decapod.BUILD.bzl`.

## Datastore encoding compatibility policy & corpus interfaces (#1937)

- **Compatibility policy specification (`docs/encoding-compatibility.md`)**: Documents `STORAGE_FORMAT_VERSION = 2`, `STORAGE_MIN_READER_VERSION = "0.144.2"`, `STORAGE_MIN_WRITER_VERSION = "0.144.2"`, `_ce_v1` / `_ce_raw` event envelope reconstruction, `task.journal.checkpoint` `schema_version` `1..=2` and `storage_components` `codec_version` `0..=1`, `DCPLCM1\0` framing, `decapod.task-transfer.v1`, additive vs strict `deny_unknown_fields` rules, and local-SQLite vs hosted-PostgreSQL logical parity (`DecapodLabs/dactyl#146`, `DecapodLabs/propodus#227`).
- **Versioned fixture manifest (`tests/fixtures/migration/corpus_manifest.json`)**: `decapod.migration-compatibility-corpus.v1` pins SHA-256 digests, byte lengths, format versions, dispositions, and expected `projection_v1_digest` / `projection_v2_digest` parity across all 9 migration/encoding fixtures.

## Wave 7 datastore compaction, `[agent_maintenance]` config, knowledge attestation, and TypeScript/Pi contracts (#1630, #1568, #657, #1277, #1711, #1118)

- **Lossless compaction CLI & RPC (`src/decapod/cli.rs::DataCommand::Compact`, `src/decapod/core/rpc.rs::StorageCompactParams`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs`)**:
  - CLI: `decapod data compact [--dry-run] [--reclaim-pages] [--format json|text]` outputs `DataCompactionReport` (`decapod.data-compaction-report.v1`) with exact pre/post byte & page counts, `events_compacted`, `prompts_deduplicated`, `components_collected`, `reclaim_executed`, `lossless_verified`, and `hosted_backend_status: "unavailable_local_only"`.
  - RPC: registers `data.compact` (`read_only = false`, `session_required = true`, aligned with `INV-SESSION-AUTH` entry enforcement) accepting `{ dry_run?: bool, reclaim_pages?: bool }`.
- **Maintenance policy & Cloud delegated grant contract (`src/decapod/cli.rs`, `src/decapod/core/db_maintenance.rs`)**:
  - `.decapod/config.toml` accepts `[agent_maintenance]` as an exclusive shorthand alongside `[governance.db_maintenance]` and `[maintenance]`; configuring more than one fails closed with `AMBIGUOUS_MAINTENANCE_POLICY`.
  - Adds `DELEGATED_GRANTS_CONTROL_OP = "propodus_delegated_grants_v1"`, `CloudDelegatedGrantStatus`, `fetch_cloud_delegated_grant_status`, `parse_cloud_delegated_grant_status`, and `evaluate_cloud_capability_with_delegated_grant`.
- **Knowledge provenance & feedback projection (`src/decapod/plugins/knowledge.rs`)**:
  - Adds `add_attested_knowledge(store, repo_root, args, scope)` and extends `KnowledgeContextRecord` with optional `supersedes_id` and `feedback_summary` (`KnowledgeFeedbackSummary`), emitting `freshness = "source_attested_current" | "source_changed_since_write" | "source_unavailable" | "not_captured_at_write"`.
- **TypeScript client & Pi extension packages (`bindings/typescript/**`, `packages/pi-decapod/**`, `tests/fixtures/darkmatter_readonly_snapshot.v1.json`)**:
  - `@decapodlabs/decapod-client@0.163.0` exports `DecapodTransport`, `DecapodClient`, `probeTransport`, `classifyDecapodError`, `createPromptProvenance`, `validateDarkmatterSnapshot`, and `DARKMATTER_SNAPSHOT_SCHEMA_VERSION`.
  - `@decapodlabs/pi-decapod@0.163.0` exports `createPiDecapodExtension` with `onPromptReceived`, `onContextResolve`, `onToolResult`, `beforeMutation`, `onSettlement`, `onResume`, `beforeValidationAndAdmission`, `switchModelOrHarness`, and `classifyDirectHostWrite`.
  - `tests/fixtures/darkmatter_readonly_snapshot.v1.json` provides the canonical offline read-only consumer snapshot verified by both Rust (`tests/houseboat_engine.rs`) and TypeScript (`bindings/typescript/test/client.test.ts`).

## Podman container-custody & Propodus Cloud Admin wire contract updates (#1379, #1859, #1886, #1896)

- **Propodus Edge JSON request contracts (`src/decapod/core/cloud_admin.rs`)**:
  - `/org-admins` (`AccountOperation::OrgAdmins`): sends `"operation": "list"|"grant"|"revoke"`.
  - `/org-recovery` (`AccountOperation::OrgRecovery`): sends `"operation": "status"|"initiate"|"confirm"|"cancel"` and `"recovery_request_id"`, reading either `recovery_request_id` or `recovery_id` from server responses.
  - `/policy-templates` (`AccountOperation::PolicyTemplates`): sends `"operation": "audit_list"|"export"|"import"|"delete"`.
  - `/org-upgrades` (`AccountOperation::OrgUpgrades`): sends `"operation": "status"|"schedule"|"approve"|"cancel"`.
- **Error taxonomy & container status contracts (`src/decapod/core/error.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/workspace.rs`, `src/decapod/plugins/container.rs`)**:
  - Adds `CloudAuthErrorCode::InvalidRequest` (`"invalid_request"`) mapped to `CloudAuthStatus::ActionRequired`, preserving session custody on HTTP 400 parameter errors.
  - Preserves structured `billing_not_configured` on non-mutating `decapod cloud orgs` billing probes rather than flattening into `OutcomeUnknown`.
  - `decapod workspace status` recognizes `/run/.containerenv` and `DECAPOD_CONTAINER=1` for Podman `in_container: true`, and `decapod auto container run` exports `DECAPOD_WORKSPACE_IMAGE` and `DECAPOD_CONTAINER=1` while splicing `DECAPOD_CONTAINER_SIGNER_SOCKET` flags before the image positional argument.

## Execution telemetry CLI/RPC/HTTP and MCP `--allow-mutations` interfaces (#1095, #872, #871)

- **Read-only telemetry CLI (`src/decapod/cli.rs::ObserveCommand::Telemetry`, `src/decapod/lib.rs::run_observe_command`)**:
  - `decapod observe telemetry [--dir <PATH>] [--after-seq <N>] [--limit <N>] [--bucket-seconds <N>] [--task-id <ID>] [--repo-id <ID>] [--expected-head-sha <SHA>] [--format json|text]`
  - Emits `ExecutionTelemetryProjection` (`schema_version = "decapod.observe.v1"`, `telemetry_schema_version = "decapod.execution-telemetry.v1"`, `read_only = true`, `authoritative = false`) or human-readable text via `render_telemetry_human`.
- **Read-only RPC & loopback HTTP (`src/decapod/core/interop.rs::RPC_OPS`, `src/decapod/core/rpc.rs`, `src/decapod/core/observability_projections/server.rs`, `src/decapod/lib.rs`)**:
  - Registers `observe.telemetry` (`read_only = true`, `session_required = false`) across `RPC_OPS`, `builtin_manifest()`, `rpc::Capability`, `ALLOWLISTED_OBSERVE_RPC_OPS`, `lib.rs` dispatch/bypass arms, and `GET /observe/v1/telemetry` on `decapod observe serve`, preserving zero two-way dispatcher/authorization drift (`check_dispatcher_authorization_drift`).
- **MCP stdio mutation gate opt-in (`src/decapod/cli.rs::McpCommand::Serve`)**:
  - Adds `--allow-mutations` (default `false`) to `decapod mcp serve`. Without `--allow-mutations`, `decapod_governed_mutate` returns `read_only_session_denied`; with `--allow-mutations`, missing/invalid session credentials return `session_required`, protected/root checkouts return `worktree_isolation_required`, and authenticated isolated `.decapod/workspaces/*` worktrees return `admitted_for_kernel_dispatch`.

## DPoP device gateway & `dactyl-db 0.19.0` Cloud Admin CLI/RPC contracts (#1878)

- **Expanded `decapod cloud` CLI subcommands (`src/decapod/cli.rs`, `src/decapod/lib.rs`)**:
  - `decapod cloud project enroll [--project-id <id>] [--organization-id <id>] [--plan-tier <tier>]` (`decapod.cloud.enroll.v1`, `AccountOperation::RepositoryEnroll`).
  - `decapod cloud billing limits [--project-id <id>]` routes through `AccountOperation::ResourceLimits` first (falling back on 404 to legacy `AccountOperation::Status`).
  - `decapod cloud admins {list|grant|revoke}` (`decapod.cloud.admins.v1`, `AccountOperation::OrgAdmins`, explicitly reiterating `#215` admin-vs-paid-seat orthogonality).
  - `decapod cloud recovery {status|initiate|approve|cancel}` (`decapod.cloud.recovery.v1`, `AccountOperation::OrgRecovery`).
  - `decapod cloud policies {list|get|apply|delete}` (`decapod.cloud.policies.v1`, `AccountOperation::PolicyTemplates`).
  - `decapod cloud upgrades {status|request|apply|cancel}` (`decapod.cloud.upgrades.v1`, `AccountOperation::OrgUpgrades`).
  - `decapod cloud status` adds non-secret boolean `first_party_origin_staged` without exposing physical origin URIs; explicit opt-in `DECAPOD_CLOUD_FIRST_PARTY_ORIGIN=1` selects `FIRST_PARTY_CLOUD_ORIGIN` (`https://api.decapodlabs.ai`).
- **Expanded JSON RPC & capabilities contracts (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs::RPC_OPS`, `src/decapod/core/docs_cli.rs`, `docs/agent/command-contracts.md`)**:
  Registers `cloud.{enroll,admins,recovery,policies,upgrades}` with `session_required = false`, typed `Cloud{Enroll,Admins,Recovery,Policies,Upgrades}Params`, matching `Capability` and `cloud` subsystem `ops` (`project.enroll`, `enroll`, `admins`, `recovery`, `policies`, `upgrades`), and aligned early-dispatch guards without touching local SQLite.
- **Typed `CloudAuthErrorCode` expansion (`src/decapod/core/error.rs`, `src/decapod/core/cloud_client.rs`)**:
  Adds typed `snake_case` error codes for DPoP (`use_dpop_nonce`, `invalid_dpop_proof`, `dpop_aud_mismatch`, `dpop_replay`, `dpop_nonce_mismatch`, `dpop_clock_skew`, `dpop_ath_mismatch`, `dpop_htu_mismatch`, `dpop_htm_mismatch`, `dpop_jkt_mismatch`, `invalid_binding`, `dpop_proof_required`, `missing_dpop_proof`, `stolen_bearer`, `device_revoked`, `device_key_expired`, `device_not_enrolled`, `refresh_reuse_detected`, `expired_credential`), org session/grant narrowing (`grant_revoked`, `grant_expired`, `scope_denied`, `repo_access_denied`), paid seats (`paid_seat_required`, `seat_capacity_exceeded`, `organization_already_enrolled`, `admin_approval_required`), tenant lifecycle (`tenant_upgrade_required`, `tenant_upgrading`, `tenant_suspended`, `tenant_archived`, `org_recovery_required`, `policy_template_conflict`), and provenance/concurrency (`provenance_origin_mismatch`, `idempotency_conflict`, `idempotency_in_progress`, `version_conflict`, `transaction_aborted`).

## Agent interoperability CLI, RPC, schema, and independent conformance surfaces (#870–#878, #1715–#1718, #1724, #1725, #1733, #1735)

- **Bounded transport CLI subcommands (`src/decapod/cli.rs::{McpCli, A2aCli}`, `src/decapod/lib.rs::{run_mcp_command, run_a2a_command}`)**:
  - `decapod mcp serve [--one-shot] [--max-requests <N>] [--max-frame-bytes <N>] [--framing auto|jsonl|content-length]`: finite, daemonless local stdio JSON-RPC 2.0 server handling `initialize`, `notifications/initialized`, `notifications/cancelled`, `ping`, `tools/list`, `tools/call`, `resources/list`, `resources/read`, and `shutdown`.
  - `decapod mcp schema [--format json|text]`: exports `McpSurfaceSchema` (tools, resources, supported protocol versions, authority boundary).
  - `decapod mcp config [--root <PATH>] [--executable <PATH>]`: emits scoped `mcpServers.decapod` JSON configuration.
  - `decapod a2a card [--format json|text]`: prints `A2aAgentCard` advertising only executable local skills and separate `conformance_layers`.
  - `decapod a2a handoff (--input <FILE> | --json <JSON>)`: validates `{ "envelope", "local_context" }` via unique-key JSON parsing, exiting non-zero on stale proof, contradictory ownership, tampered digests, or `claims_local_authority = true`.
- **Read-only JSON RPC ops (`src/decapod/core/interop.rs::RPC_OPS`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**:
  - Registers 7 read-only, session-free, storage-independent RPC operations: `interop.envelope.verify`, `interop.drift.check`, `interop.registry.query`, `interop.skills.select`, `interop.rules.evaluate`, `interop.rules.taxonomy`, and `interop.overlap.classify`.
  - Updates `transport:mcp` and `transport:a2a` in `interop::builtin_manifest()` to `implementation_status = "implemented"` with truthful `evidence.state = "not_run"`, while `transport:acp` remains `intentionally_not_used`.
- **Normative schema, fixtures, docs & conformance suite**:
  - `assets/schemas/agent-interop-envelope-v1.schema.json`: Draft 2020-12 JSON Schema for `decapod.governance-envelope:v1`.
  - `tests/fixtures/agent_interop_vectors.v1.json` + `tests/fixtures/agent_interop_reference_consumer.py` + `tests/agent_interop_conformance.rs`: 26 pinned adversarial and positive-twin vectors verified across Decapod, an independent raw-JSON Rust verifier, and an independent Python stdlib consumer.
  - `docs/conformance/governance-envelope-v1.md` and `docs/architecture/agent-interop-adr.md`: normative profile specification and `#1735`-aligned `proven / partial / target` ADR cross-reference.

## Read-only observability CLI, RPC, and loopback HTTP interfaces (#860, #874, #1712-#1714, #1719-#1720, #1723, #1727-#1728, #1730-#1732)

- **Read-only CLI (`src/decapod/cli.rs::ObserveCli`, `src/decapod/lib.rs::run_observe_command`)**:
  - `decapod observe specs [--dir <PATH>] [--offset <N>] [--limit <N>] [--include-excerpts] [--anchor-path <REL>] [--start-line <N>] [--end-line <N>] [--format json|text]`
  - `decapod observe timeline [--dir <PATH>] [--after-seq <N>] [--limit <N>] [--stream <NAME>] [--format json|text]`
  - `decapod observe workspace [--dir <PATH>] [--offset <N>] [--limit <N>] [--anchor-path <REL>] [--start-line <N>] [--end-line <N>] [--format json|text]`
  - `decapod observe validation-plan [--dir <PATH>] [--require <R_ID>...] [--format json|text]`
  - `decapod observe pr-manifest [--dir <PATH>] [--planned-file <REL>...] [--format json|text]`
  - `decapod observe context-provenance [--dir <PATH>] [--offset <N>] [--limit <N>] [--task-id <ID>] [--repo-id <ID>] [--format json|text]`
  - `decapod observe serve [--dir <PATH>] [--bind 127.0.0.1:0] [--token-stdin | --auth-token <TOK>] [--allow-remote] [--max-requests <N>] [--max-body-bytes <N>] [--tenant-id <ID>] [--repo-id <ID>...] [--revoked-token-id <ID>...]`
  - All `decapod observe` commands are strictly read-only, sessionless, offline-first, and emit `schema_version = "decapod.observe.v1"`, `read_only = true`, `authoritative = false`.
- **Read-only JSON RPC ops (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`, `src/decapod/lib.rs::rpc_handlers::handle_observe`)**:
  - Registers `observe.specs`, `observe.timeline`, `observe.workspace`, `observe.validation_plan`, `observe.pr_manifest`, and `observe.context_provenance` (`read_only = true`, `session_required = false`, worktree/mandate bypass aligned in `lib.rs`).
- **Loopback HTTP endpoints (`src/decapod/core/http_transport.rs`, `src/decapod/core/observability_projections/server.rs`)**:
  - `decapod observe serve`: accepts `GET /observe/v1/{specs,timeline,workspace,validation-plan,pr-manifest,context-provenance}` and `POST /rpc/v1` restricted exclusively to `ALLOWLISTED_OBSERVE_RPC_OPS`, setting `X-Decapod-Read-Only: true`, `X-Decapod-Snapshot-Id`, `Cache-Control: no-store`, and `X-Content-Type-Options: nosniff`. Mutating RPC operations return `403 read_only_enforced`; non-`GET`/`POST` HTTP methods return `405 method_not_allowed`.
  - `decapod rpc --http-server`: retains `POST /rpc/v1` while enforcing request-bound `Idempotency-Key` (`409 idempotency_conflict`), `X-Decapod-Request-Id` (`409 replayed_request`), bounded entry/byte cache (`503 idempotency_capacity_exceeded`), uncertain-outcome non-replay (`409 unknown_outcome_reconcile_required`), and bounded child timeouts/output caps (`504`/`502`).

## Mechanical clarity CLI, accepted-policy `main_merge`, historical exceptions, and ledger APIs (#1083, #1084, #1093, #1097, #1365, #1468, #1569, #1691, #1726, #1729, #1761, #1762, #1768, #1907)

- **Clarity validation CLI (`src/decapod/cli.rs::ValidateCli`, `src/decapod/lib.rs::run_validate_command`, `src/decapod/core/artifact_clarity.rs`)**:
  - `decapod validate --clarity [--profile ste-lite|ste-strict|custom] [--format text|json]` evaluates durable governance artifacts (`.decapod/governance.json` excluding human prompt fields and `.decapod/managed/specs/*.md`) deterministically and outputs `decapod.artifact-clarity.v1` (`formal_asd_ste100_compliance: false`, `deterministic: true`, `findings[]`). Exits non-zero (`CLARITY_VALIDATION_FAILED`) on error-severity findings.
- **Configuration contract (`src/decapod/cli.rs::GovernanceConfig`, `src/decapod/core/docs_cli.rs`)**:
  - Adds `[governance].main_merge` (`bool`, default `false`, omitted when false). Candidate-branch opt-in beyond accepted base policy fails closed with `POLICY_SELF_AUTHORIZATION_REJECTED`.
- **Offline historical exception carrier (`src/decapod/core/governance_document/historical_exception.rs`)**:
  - Accepted base trust root `.decapod/historical-exception-signers.json` (`decapod.historical-exception-signers.v1`) and `DECAPOD_HISTORICAL_EXCEPTION_DECISION` (`decapod.historical-exception.v1`), producing `decapod.historical-exception-judgment.v1` with `history_proven: false`.
- **Rust core interfaces (`src/decapod/core/obligation_ledger.rs`, `src/decapod/core/formal_obligations.rs`, `src/decapod/core/governance_document/semantic_integrity.rs`)**:
  - Exposes typed deterministic evaluators `derive_obligation_ledger` (`decapod.obligation-ledger.v1`), `StagnationTracker`, `verify_outcome_claim_anchor`, `build_completion_report_4d` (`decapod.completion-report-4d.v1`), `ApprovalLedger`, `evaluate_trusted_grader` (`decapod.trusted-grader-report.v1`), `evaluate_root_conservation`, `evaluate_main_merge_authorization`, `validate_semantic_governance_integrity`, `detect_governance_theater_diff`, `verify_formal_obligation` (`decapod.formal-obligation.v1` / `decapod.formal-obligation-verdict.v1`), and `CapacityAccountingState`.

## Maintenance WAL checkpoint, legacy TODO logical recovery, read-only analyze, workspace effective-state/publish planning, and pre-build validate (#1568, #1657, #1279, #1071, #1064, #1047)

- **Database maintenance CLI & RPC (`src/decapod/cli.rs::DatabaseMaintainCommand`, `src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs`)**: Adds `decapod data db maintain wal-checkpoint [--timeout-ms <0..=5000>]` (and RPC `data.database.wal_checkpoint` with `DatabaseWalCheckpointParams`, returning `null` for `busy`, `log_frames`, and `checkpointed_frames` when the DB exists because execution routes through Dactyl's write path), `lock-inspect` (`db.lock.diagnose`), plus visible aliases `diagnose` (`inspect`) and `integrity-check` (`verify`). Accepts `[maintenance]` alongside `[governance.db_maintenance]` in `.decapod/config.toml`.
- **Legacy TODO recovery CLI (`src/decapod/core/todo.rs::TodoJournalCommand::ReconcileLegacy`)**: Extends `decapod todo journal reconcile-legacy` with `--export <PATH>`, `--quarantine`, and `--import-missing` (mutually exclusive with `--prepare-only` and requiring `--expected-review <sha256>` for mutating actions). Review responses expose `quarantine_review_sha256`, `logical_summary`, `can_quarantine`, and `can_import_missing`.
- **Read-only analysis CLI (`src/decapod/cli.rs::Command::Analyze`, `AnalyzeCli`)**: Adds `decapod analyze [--read-only] [--format text|json] [--max-files N] [--max-bytes N] [--timeout-ms N] [--draft-spec] [PATH]` returning `decapod.analyze-readonly.v1` JSON or concise text with zero repository/SQLite/session mutations.
- **Workspace effective-state & publication planning CLI (`src/decapod/cli.rs::WorkspaceCommand`, `WorkspacePublishMode`)**: Adds `visible_alias = "effective-state"` and `--format text|json` to `WorkspaceCommand::Diagnose`, plus `--pr <N>`, `--branch <NAME>`, `--mode full|governance-only`, and `--dry-run` (`decapod.workspace-publish-plan.v1`) on `WorkspaceCommand::Publish` (and `pr_reused` + `mode` on `PublishResult`).
- **Pre-build validate CLI (`src/decapod/cli.rs::ValidateCli::pre_build`)**: Adds `decapod validate --pre-build [--format text|json]` returning `decapod.pre-build-validate.v1` with `scope: "pre_build"`, `read_only: true`, `publication_ready: false`, and `proof_ready: false`.

## Cloud parity inspection, constitution overlays, and precedence RPCs (#1895, #877)

- **Parity CLI and RPC (`#1895`)**: Adds `decapod capabilities parity [--dir <PATH>] [--format text|json]` and read-only RPC `interop.cloud_parity` returning `decapod.cloud-parity-report.v1`, plus explicit unsupported Cloud lease renewal refusal (`CLOUD_LEASE_RENEW_UNSUPPORTED`) in `src/decapod/core/cloud_parity_matrix.rs` and `src/decapod/core/interop.rs`.
- **Constitution overlay CLI, RPC, and manifest (`#877`)**: Adds `decapod constitution get --resolved`, `decapod constitution search` provenance metadata, and `decapod constitution overlay {status|verify|import|clear}` (`src/decapod/core/constitution_cli.rs`, documented in `src/decapod/core/docs_cli.rs` and `docs/agent/command-contracts.md`). Adds read-only RPC `constitution.overlay.status` (`handle_constitution_overlay_status` in `src/decapod/lib.rs`, schema types `ConstitutionOverlayStatusParams`/`ConstitutionOverlayStatusResult` and extended `ContextResolveResult`/`ContextCapsule`/`ConstitutionGetParams`/`ConstitutionGetResult` in `src/decapod/core/rpc.rs`), plus `authority_hierarchy` (`AuthorityHierarchyEntry`) on `InteropManifest` in `src/decapod/core/interop.rs`.

## First-class `decapod cloud` CLI & JSON RPC admin contracts (#1896, #1836, #1835, #1877)

- **CLI subcommands (`src/decapod/cli.rs::CloudCommand`, `src/decapod/lib.rs::run_cloud_command`)**:
  - `decapod cloud orgs [--project-id <id>]`: outputs `decapod.cloud.orgs.v1` with `organization_id`, `cloud_org_id`, `slug`/`display_name`, `admin`, `paid_repo_seat_assigned`, `paid_repo_count`, `org_admin_without_paid_seat`, `access_model_note`, and response header `warnings`.
  - `decapod cloud members {list|assign|revoke-seat|revoke-member|transfer-ownership|project-settings}`: outputs `decapod.cloud.members.v1`; `list` supports `--organization-id`/`--org`, `--project-id` (`access_details`), and integer `--after`; `assign` takes `--project-id` + `--slot`; `revoke-seat` supports project-scoped `Manage` (`--project-id` + `--slot` or `--member-account-id`) and org-slot `Register` (`--slot`); `revoke-member` and `transfer-ownership [--expected-revision]` take `--member-account-id` UUID; `project-settings` updates `--project-id` + `--project-name`.
  - `decapod cloud invites {list|create|cancel|accept}`: outputs `decapod.cloud.invites.v1` with `membership_grants_paid_seats: false` and explicit zero-paid-seats notice; `accept --invitation-id <uuid> --secret-stdin` reads the one-time secret strictly from stdin (zero secret flags exist on CLI).
  - `decapod cloud identity {prepare-link|confirm-link|resolve-quarantine|revoke-link}`: uses `CloudIdentityProvider::{Google,Github,Gitlab}` and `CloudQuarantineDecision::{Confirm,Revoke}`; `confirm-link --intent-id <uuid> --secret-stdin` reads `stepup_secret` strictly from stdin.
  - `decapod cloud billing {portal|limits}`: outputs `decapod.cloud.billing.v1`; `portal [--organization-id]` validates strict `https://` origin + zero credentials; `limits [--project-id]` projects `resource_limits`, `spend_cap_status`, and `spend_cap_warning` (true on `warning | overage_cap_exhausted | exhausted | cap_reached`).
- **JSON RPC ops (`src/decapod/core/rpc.rs`, `src/decapod/core/interop.rs::RPC_OPS`, `src/decapod/lib.rs`)**:
  Registers `cloud.{orgs,members,invites,identity,billing}` with `session_required = false`, typed `Cloud{Orgs,Members,Invites,Identity,Billing}Params`, and `SubsystemInfo` entries; dispatches early via `run_cloud_admin_rpc` (with `execute_rpc` parity and `is_cloud_file_only_command` / `rpc_op_requires_worktree` / `rpc_op_bypasses_session` / `rpc_op_skips_mandate_enforcement` alignment) without creating `.decapod/data/decapod.db`. Rejects `--params` argv secrets in `parse_rpc_request` and redacts secrets from receipts/errors/traces (`cloud_auth_diagnostic_code` attaches serialized `CloudAuthDiagnostic` in `RpcError.details`). Regenerated `docs/agent/command-contracts.md` via `decapod docs build` (`src/decapod/core/docs_cli.rs`).

## Effective operation grant explanation, delegation CLI, and guidance hygiene (#1905, #1893)

- **Read-only CLI grant explanation (`src/decapod/plugins/policy.rs::PolicyCommand::Grant`)**:
  `decapod govern policy grant --command <OP> [--path <PATH>] [--task-id <ID>] [--resource <RES>] [--recipient <AGENT>] [--budget-units <N>] [--expected-prestate <DIGEST>] [--harness-id <ID>] [--format text|json]` evaluates `EffectiveOperationGrant` (`decapod.effective-grant.v1`) read-only (`observing = true`, `is_read_only_operation` admits `policy.grant` and `*.explain`), printing bounded text or JSON (`decision`: `allowed | denied | unproven | stale`, `reasons`, `effective_allowances`, `effective_denials`, `effective_max_budget_units`, `remaining_delegation_depth`, `cumulative_budget`, `target_fingerprint`, `approval_ids_matched`, `prestate`, `layers`, `execution_outcome`).
- **Read-only RPC interface (`src/decapod/core/rpc.rs::PolicyGrantExplainParams`, `src/decapod/core/interop.rs::RPC_OPS`, `src/decapod/lib.rs::rpc_handlers::handle_policy_grant_explain`)**:
  Registers `policy.grant.explain` (`read_only: true`, `session_required: false`) in `RPC_OPS`, generates `### Operation: PolicyGrantExplain` in `docs/agent/command-contracts.md`, binds actor identity strictly from `current_agent_id()`, and returns the computed `EffectiveOperationGrant` JSON payload.
- **Task delegation subcommand (`src/decapod/core/todo.rs::TodoCommand::Delegate`)**:
  `decapod todo delegate --parent <TASK_ID> [--child <TASK_ID>] [--recipient <AGENT>] [--allow <PATTERN>...] [--deny <PATTERN>...] [--op <OP>...] [--resource <RES>] [--budget-total <N>] [--budget-child <N>] [--depth <N>]` records monotonic parent-to-child delegation bounds atomically in `events::TODO` (`todo::schema()` exposes `"delegate"`).
- **Guidance & context hygiene (`#1893`)**:
  CLI help (`--help`, `validate --help`, `init --help`, `govern --help`), `decapod docs ingest`, `context.resolve`, `local_project_specs_context`, and `.decapod/managed/specs/*` exclude maintainer-only development entrypoint-version-drift override guidance while keeping `.decapod/config.toml` parsing backward-compatible.

## Composed capability contract CLI & RPC interfaces (#1906)

- **Read-only CLI (`decapod capabilities contracts`, `src/decapod/cli.rs::CapabilitiesCommand::Contracts`, `src/decapod/lib.rs::run_capabilities_command`)**:
  `decapod capabilities contracts [--fixture] [--contract <PATH>] [--dir <PATH>] [--format text|json]` inspects composed service capability contracts without startup migrations, SQLite initialization, session acquisition, or network calls. `--fixture` executes the deterministic `Decapod -> Dactyl -> Propodus` compatibility suite (`decapod.capability-compatibility-fixture.v1`), and `--contract <PATH>` evaluates a candidate `decapod.capability-contract.v1` JSON file against accepted project policy (`decapod.capability-inspection.v1`). Existing `decapod capabilities [--format json|text]` output remains unchanged.
- **Read-only RPC (`interop.capability_contracts`, `src/decapod/core/interop.rs`, `src/decapod/core/rpc.rs::InteropCapabilityContractsParams`)**:
  Registered in `interop::RPC_OPS` with `read_only = true`, `session_required = false`, and bypassed worktree/mandate mutations in `src/decapod/lib.rs`. Accepts `{ fixture?: bool, contract?: object }`, returning `InteropCapabilityContractsResult` with `input_origin` (`"repository_pinned_contracts"` or `"caller_supplied"`) and `canonical_state_verified = false`.
- **Schema contract (`assets/schemas/capability-contract.schema.json`)**:
  Draft 2020-12 strict schema (`additionalProperties = false`, `$id = https://decapod.dev/schemas/capability-contract-1.0.0.schema.json`) enforced by `tests/assets_schema_contract.rs`.

## Container snapshot precheck, `--heartbeat` lease extension, and shared measurement contracts (#1881, #1837, #1884, #1838)

- **Interactive container workspace precheck (`src/decapod/core/workspace.rs`)**:
  - `decapod workspace ensure --container` fails early into `status: "pending"` with `BlockerKind::Unauthorized` (`WORKSPACE_CONTAINER_SNAPSHOT_DENIED (<code>): <detail>`) when canonical `db.backup` policy is disabled/denied, without invoking `docker`/`podman build`.
  - When backup is permitted, the emitted launch command stages `decapod.db` inside `.decapod/backups/container-store.XXXXXX` (`mkdir -p -m 700`) and mounts it read-only to `/tmp/decapod-store.db`.
- **`decapod todo renew --heartbeat` (`src/decapod/core/todo.rs::TodoCommand::Renew`)**:
  - Adds `--heartbeat` boolean flag to `decapod todo renew --id <ID> [--lease-seconds <N>]`. Extends `lease_expires_at` only if `now + lease_secs > previous_secs` while keeping `lease_generation` and `revision` unchanged; returns `LEASE_HEARTBEAT_STALE` if inactive, wrong holder, or generation mismatched.
  - `DECAPOD_VALIDATE_LEASE_TTL=warn` emits `VALIDATION_LEASE_TTL_LOW` hinting `decapod todo renew --heartbeat --id <task_id> --lease-seconds <secs> before running validation`; `DECAPOD_VALIDATE_LEASE_TTL=renew` triggers `heartbeat_claim_lease`.
  - Cloud-mode `TodoCommand::Renew` (including `--heartbeat`) continues rejecting early in `check_cloud_todo_preflight` with `CLOUD_LEASE_RENEW_UNSUPPORTED`.
- **Read-only freshness identity (`src/decapod/core/native_proof.rs::capture_readonly_identity`)**:
  Preserves identical digest format (`measured_toolchain_inputs`), byte budget enforcement, deadline, and cancellation behavior while hashing each distinct file path once per capture call.

## Portable policy-transition carriers and target-scoped diagnostics (#1833, #1832)

- **Signed CI approval carrier (`docs/agent/repository-readiness.md`, `src/decapod/core/repository_policy_approval.rs`)**:
  - Accepted base signer manifest at `.decapod/repository-policy-signers.json` (`schema = "decapod.repository-policy-signers.v1"`, `keys` mapping key IDs to 64-hex raw 32-byte Ed25519 public keys).
  - Environment carrier `DECAPOD_REPO_TRANSITION_APPROVAL` holding JSON `schema = "decapod.repository-policy-approval.v1"`, `key_id`, `transition_id`, `issued_at`, `expires_at` (`<= 86_400s` window), and 128-hex `signature` over `["decapod.repository-policy-approval.v1", key_id, transition_id, issued_at, expires_at]`.
- **Cloud policy approval interface (`src/decapod/plugins/policy.rs::run_policy_cli_in_workspace`, `src/decapod/core/repository_policy_approval.rs::approve_cloud`)**:
  - `decapod govern policy approve --id <transition-id> --scope repo.pr-readiness.v1` on a Cloud-configured repository records a `propodus_governance_v1` decision (`authorize_exception`) and prints `DECAPOD_REPO_TRANSITION_DECISION_ID=<uuid>` for Cloud validation (`verify_decision`). Without `supabase-cloud`, Cloud approval/verification fails closed with `CLOUD_POLICY_APPROVAL_UNSUPPORTED`.
- **Target-scoped readiness rejection diagnostic (`src/decapod/core/validation_history.rs::current_target_only_diagnostic`, `src/decapod/lib.rs`, `src/decapod/plugins/verify.rs`)**:
  - Adding, removing, or modifying `proof.repository_contract.targets` triggers `ACCEPTED_REPOSITORY_CONTRACT_CHANGED`. When `HEAD` holds only target-scoped validation proof (`--target <name>`), `workspace publish` (`enforce_workbranch_readiness_before_push`) and `qa verify` (`run_validate_and_hash_detailed`) emit `TARGET_SCOPED_PROOF_REJECTED` instructing the caller to run unscoped `decapod validate`.

## Cloud Wave 2 CLI, error diagnostics, and hosted workspace interfaces (#1836, #1835, #1886)

- **`decapod cloud` subcommands (`src/decapod/cli.rs::CloudCommand`)**:
  - `decapod cloud status [--live]`: Without `--live`, emits private local
    session/device state without network calls (`server_readiness: "not_checked"`).
    With `--live`, queries `AccountOperation::Status` (`operation: "resource_limits"`)
    and includes `resource_limits`, `spend_cap_status`, `spend_cap_warning`, and
    redacted header `warnings`.
  - `decapod cloud devices [--live]`: Reports non-secret `DeviceKeyInventory`
    records (`origin`, `repository`, `jkt`, optional `device_key_id`, `backend`,
    `scope`, `keystore_policy`, `os_keychain_available`) without key material;
    `--live` checks project authorization and surfaces `CloudMetadataWarning`s.
  - `decapod cloud revoke [--all] [--device-id <jkt-or-id>] [--session-logout] [--local-only]`:
    Supports offline `--local-only` cleanup, explicit DPoP-signed
    `--session-logout` (`action = "logout"`, mandatory enrolled device signer),
    or management revocation (`--all` / `--device-id`).
- **Typed cloud error mapping (`src/decapod/core/error.rs::CloudAuthStatus`)**:
  Adds `QuotaExceeded` (`quota_exceeded`, `AdapterErrorKind::Quota`),
  `OverageCapExhausted` (`overage_cap_exhausted`), and `ProviderDisabled`
  (`provider_disabled`), all mapped to `FailureKind::Authorization` in
  `cloud_todo_operation` and carrying zero upstream error strings.
- **Hosted workspace & validation boundary (`src/decapod/core/cloud_workspace.rs`)**:
  When accepted `.decapod/config.toml` selects `backend = "cloud"`,
  `decapod workspace ensure` (and RPC `workspace.ensure`) bind or reconcile
  `CloudCustodyRecord` via `get_operation`, seed branch governance from hosted
  tasks (`hosted_tasks_for_governance_seed`), reject direct unsupported
  `todo renew` with `CLOUD_LEASE_RENEW_UNSUPPORTED`, and support host-relay
  container execution (`DECAPOD_CLOUD_CONTAINER_RELAY=1`) via
  `RelayProofControlTransport` without exposing tokens or creating `decapod.db`.

## Pay-and-use Cloud CLI flags, auth diagnostics, and pricing URL contract (#1877, #1896)

- **Managed project commands (`src/decapod/cli.rs`, `src/decapod/lib.rs`, `src/decapod/core/cloud_project.rs`)**:
  `decapod cloud project use <CHOICE> [--org <ORGANIZATION_ID>]` and `decapod cloud project create <NAME> [--org <ORGANIZATION_ID>]` confirm organization ownership across `cloud_project::execute`. `ProjectView` includes `organization_id: Option<String>`, and `decapod cloud projects` appends `({organization})` in text mode when present.
- **Cloud auth & todo operation diagnostics (`decapod.cloud.auth.v1`, `decapod.cloud.todo-operation.v1`)**:
  `CloudAuthStatus` serializes as snake_case JSON values `registration_required`, `provider_link_stepup_required`, `payment_required`, `pending_fulfillment`, `admin_approval_required`, and `organization_already_enrolled`. When repository enrollment is actionable (`payment_required`, `entitlement_required`, and seat-required aliases), diagnostics attach `"enrollment_url": "https://decapodlabs.ai/pricing?repo=<owner%2Frepo>"` (or `"https://decapodlabs.ai/pricing"` when no valid slug is present) and render `; enroll: <url>` in human error text. `cloud_todo_operation::Diagnostic` propagates `enrollment_url` alongside `operation_id` and `authorization_url` without altering `OperationRecord` schema compatibility.
- **Additive server account-status response fields (`src/decapod/core/cloud_project.rs::Response`)**:
  Supports optional `authorization_state`, `pending_fulfillment`, `cloud_org_id`, `admin`, `repo_assigned`, `organizations`, and `projects[].organization_id` with `#[serde(default)]`, preserving full backward compatibility with legacy payloads.
- **Verified offline & unit proof coverage (`tests/unit/core/cloud_project_tests.rs`, `tests/common/cloud_managed_scenarios.rs`, `tests/unit/core/propodus_tests.rs`, `tests/cloud_backend_storage.rs`)**:
  Covers URL encoding/validation, all P0 status code & `FailureKind` mappings, `admin=true, repo_assigned=false` orthogonality, immutable `cloud_org_id` surfacing, `payment_required` / `pending_fulfillment` session preservation and automatic resume, `--org` selection and request-ID isolation, headless JSON secret-redaction checks, and zero local `decapod.db` creation on Cloud init refresh.

## Bounded context and host observations

`context.resolve` retains its fragment contract and adds selection reasons, stable source identities, a scoped advisory knowledge projection, and current governed-plan context with explicit task binding. It returns an explicit no-match result for advisory queries and retains mandatory obligations. New capsule and bundle fields are versioned. Legacy hashes stay stable when the optional fields are absent. The complete context envelope is capped at 262,144 bytes, with at most twelve fragments and 8,192 excerpt bytes.

On Local, an explicit knowledge query without eligible lexical terms selects
zero advisory records. Omitting the query still admits scope-based advisory
selection. The RPC continues to return its mandatory context.

For Local advisory knowledge, `valid_until` includes the earliest future
effective start or end of an in-scope federation record as well as record
expiry (#2051). The existing epoch-seconds value bounds temporal freshness.
`ContextResolveParams` adds optional `as_of` (accepting `<epoch>Z` or RFC3339
with explicit timezone offset) so `context.resolve` separates point-in-time
historical queries (`evaluation_mode = "historical_as_of"`) from current
operative resolution (`evaluation_mode = "current_operative"`). Every
`KnowledgeContextRecord` preserves distinct `temporal` (`TemporalFacets`:
`event_time` + `event_time_precision`, `observed_at`, `recorded_at`,
`source_revision`, `decision_effective_at`, `decision_revoked_at`,
`uncertainty_flags`), `lineage` (`TemporalLineageRef`: `repository`, `stream`,
`sequence`, `event_id`, `source_revision`, `task_revision`,
`custody_generation`), `claim_evolution` (`ClaimEvolutionKind`), and
`allegation_count`, while `KnowledgeContext::historical_references` surfaces
bounded (`<= 16`) revoked decisions, late retellings, repeated allegations,
and subordinate disputes without leaking conflict bodies or cross-task scopes.
`knowledge::record_temporal_metadata`, `knowledge::revoke_knowledge_decision`,
`federation::record_node_temporal_metadata`, and `federation::revoke_node_at`
persist these facets in canonical `events` streams without schema migration.
`ActivityTimelineProjection` attaches optional `temporal` and `lineage` fields
per `TimelineEntry` plus `TimelineHistoryMarkers` (`gap_detected`,
`partial_history`, `compacted_history`, `current_snapshot_only`,
`independent_coordinates`). Verified in `tests/unit/plugins/knowledge_tests.rs`,
`tests/derived_replay_1936.rs`, `tests/observability_projections.rs`, and
`tests/context_capsule_rpc.rs`.

`infer boundary --input` accepts a bounded `decapod.native-boundary.v1` request with a host agent ID, including the single-shot `begin_run`, `record_evidence`, and `finalize` lifecycle composition variants (`#2273`). `trace flight-recorder compare --input` reads compact outcome observations and preserves missing metrics and incomplete runs. `trace flight-recorder acceptance --capture` continues to correlate the independently captured observer inputs.

`mentor.obligations` accepts authenticated queries before source authoring. The reflection engine verifies workspace and task custody before it updates a continuation. Its result does not grant publication authority.

## Caller-supplied validation report projections (#1726)

Every `interop.project` result adds optional `input_origin=caller_supplied` and
`canonical_state_verified=false`. These describe the operation/approval/report
input, not the receipt proving that the transformation itself ran. Caller input
cannot override these output fields. The original per-kind `source` remains an
input-type label, not authenticated producer provenance. Reported approval and
denial statuses remain display data; their remediation no longer claims that
the corresponding canonical policy operation occurred. Only the existing
policy owner can establish a real grant or denial.

`interop.project` with `kind=validation_report` remains a successful read-only
transformation; outer RPC success does not verify its input. The reported
`status`, candidate, epoch and identifiers remain visible. `proof_judgment` for
a well-formed reported PASS is `not_proven` and `publication_ready` is false,
including plausible receipt digests and caller-matched verifier/rule identities.
Reported failed, stale and unknown inputs retain their existing classifications.
The optional additive `proof_reason` explains that these are caller-supplied
reports and directs the reader to canonical validation for the exact candidate
and accepted base. A copied genuine report also cannot prove present currency
through a pure transformation. Current proof must come from the canonical owner.
Existing actual-binary controls execute counterfeit, negative/stale and ordinary
negotiation recovery without provider, custody or gate-skip overrides.

## Reversible repository integration removal (#1704)

`decapod integration {preview, remove, restore}` exposes a repository-level
removal lifecycle grounded in `src/decapod/core/integration_removal.rs` and
dispatched before session/migration startup in `src/decapod/lib.rs`:

- **Read-only preview (`decapod integration preview [--dir <path>] [--format text|json]`):**
  Performs zero filesystem, Git, SQLite, session, or network mutations. Returns
  `IntegrationPreviewReport` listing `generated`, `edited`, `authored`,
  `unknown`, and `active` resources separately, plus actionable `blockers` and
  `authority_boundaries`.
- **Bounded removal (`decapod integration remove --authorize [--dir <path>] [--format text|json]`):**
  Requires explicit `--authorize` (and refuses `--dry-run` with guidance to use
  `preview`). Fails closed (`exit != 0`) on symlink replacement
  (`INTEGRATION_SYMLINK_REFUSED`), active custody (`INTEGRATION_ACTIVE_CUSTODY`:
  todo leases, `authoring_bindings`, registered/non-empty `.decapod/workspaces/`,
  held workspace/storage locks), or uncertain ownership
  (`INTEGRATION_UNCERTAIN_OWNERSHIP`). Removes only positively owned,
  unchanged generated files (via `.decapod/managed/integration_ownership.json`
  or verified release/fingerprint markers on legacy repos) and owned
  `DECAPOD_GITIGNORE_RULES` lines in `.gitignore`. Preserves edited/authored/unknown
  files, `*.bak` backups, `.decapod/data/`, `.decapod/governance.json`, global
  config, and credentials. Writes `.decapod/integration-restore-manifest.json`
  atomically (`status = "in_progress"` -> `"applied"`) before deleting files so
  interrupted or repeated removals remain idempotent.
- **Restore (`decapod integration restore [--dir <path>] [--manifest <path>] [--format text|json]`):**
  Losslessly restores captured files (including Unix file modes) and
  `.gitignore` entries from `.decapod/integration-restore-manifest.json`, while
  failing closed if the manifest is missing/unsupported or if a destination
  became a symlink or holds conflicting authored content.
- **Separate authority boundaries:** `--purge-state`
  (`PERMANENT_STATE_DELETION_BOUNDARY`) and `--remove-protected-governance`
  (`PROTECTED_GOVERNANCE_REMOVAL_BLOCKED`) are refused by integration removal.

## Delegated cgroup parent selection and cgroup diagnostics (#1820)

`decapod auto container run` (`src/decapod/plugins/container.rs::ContainerCommand::Run`)
accepts an optional `--cgroup-parent <path-or-slice>` flag and honors the
`DECAPOD_CONTAINER_CGROUP_PARENT` environment variable (CLI flag takes precedence;
`container::schema()` exposes both `"cgroup_parent"` and `"cgroup_parent_env"`).
All explicit and detected values pass `validate_cgroup_parent` fail-closed before
any runtime probe or workspace clone: only canonical absolute cgroup hierarchy
paths (`/delegated/parent`, without `/sys/fs/cgroup` mount prefixes, root `/`,
trailing slashes, empty segments, `.` or `..` traversal, whitespace, control
characters, leading `-`, or metacharacters) and systemd slice names (`*.slice`)
are accepted; invalid values fail with `container_invalid_cgroup_parent`.

When no explicit parent is supplied and local `podman info` reports rootless
`cgroupfs` on cgroup v2 (`serviceIsRemote: false`), `detect_delegated_cgroup_v2_parent_from`
reads `/proc/self/cgroup` (`0::<path>`) and walks upward from the caller's cgroup
to the deepest non-root ancestor under `/sys/fs/cgroup` that is a real directory
(no symlink traversal), writable by the current user, and enables `cpu`, `memory`,
and `pids` in `cgroup.subtree_control`. `build_docker_spec` injects
`--cgroup-parent <validated-parent>` while preserving `--pids-limit 512`,
`--memory`, and `--cpus` unchanged; cgroups are never disabled.

`classify_container_failure` distinguishes OCI/cgroupfs permission errors
(`crun`/`runc` `cannot set limits without cgroups`, `/sys/fs/cgroup` permission
denied, `unable to apply cgroup configuration`, `cgroup.subtree_control`/`cgroup.procs`
errors) as `container_cgroup_permission_denied` with delegated cgroup parent
remediation, leaving actual workspace ownership and Git lockfile failures under
`container_workspace_permission_denied`. `RunSummary` exposes the resolved
`cgroup_parent` field for observability.

## Explicit path scope preservation and reconciliation (#1760)

Explicit task path declarations (`--scope 'paths:[...]'`) are parsed once via
`core::fleet_coord::parse_scope_entries` (delegating `paths:` prefixes to
`core::fleet_coord::declared_paths`) rather than naive comma splitting. That
single bounded JSON-array parser preserves both JSON array separators and commas
embedded inside literal relative paths (such as `docs/a,b.md`) across
`infer orientation` (`allowed_scope`), `workspace::initialize_workbranch_governance_at`
(`BranchWorkContext.scope`), `trajectory::fresh_trajectory` / `record_trajectory`
(`repo_scope`), and `custody::bootstrap_intent` (`intent.constraints`), keeping
`todo get`, `infer orientation`, `govern trajectory get`, and `govern state resolve`
consistent without weakening `declared_paths` validation or modifying legacy
comma-separated scopes.

Already-generated fragmented scope projections in `.decapod/governance.json`
are repaired through `decapod govern trajectory reconcile-scope [--task-id <id>] [--run-id <id>]`
(`core::governance_document::reconcile_scope_projections`). Before mutating any
projection, reconciliation resolves a single unambiguous task binding
(`SCOPE_RECONCILIATION_AMBIGUOUS_TASK` / `SCOPE_RECONCILIATION_TASK_REQUIRED`),
verifies that existing fragments match the task's legacy comma-split projection
(`SCOPE_RECONCILIATION_AMBIGUOUS`), and requires the prior governance document to
be committed in Git (`SCOPE_RECONCILIATION_ARCHIVE_REQUIRED` via `recoverable_in_git`).
Repair restores canonical sorted paths in both `sections.trajectory.repo_scope`
and `intents.<id>.constraints`, recomputes `trajectory.artifact_hash`, invalidates
`sections.plan.state` back to `DRAFT` when changes occur, preserves original
recorded intent, prior custody events, checks, loops, and checkpoints, and is
idempotent (`SCOPE_ALREADY_CANONICAL`) on repeat invocations.

## Unified Local/Cloud CLI, auth, container credentials, repository tiers, and proof acceptance (#1809, #1808, #1769, #1778, #1590, #1033, #1040, #1066)

- **Unified Local/Cloud CLI, env, and store envelopes (#1808, #1769)**:
  `src/decapod/cli.rs` exposes `DECAPOD_CLOUD_API_URL`, `DECAPOD_CLOUD_PROVIDER`,
  `DECAPOD_CLOUD_DATASTORE`, and legacy `DECAPOD_PROPODUS_API_URL` (emitting
  structured `decapod.deprecation.v1` notices on stderr). `CapabilitiesReport`
  exposes `backends` (`local` / `Decapod Local`, `cloud` / `Decapod Cloud`),
  `backend.local`/`backend.cloud`, and the `cloud` subsystem. `propodus.rs`
  accepts `decapod.cloud.store` (`v1`) envelopes and `Decapod-Cloud-*` headers
  alongside legacy compatibility envelopes. `docs/book/src/index.md` and
  `docs/book/src/custom.css` present **Decapod Local** vs **Decapod Cloud**
  linking to `https://decapodlabs.github.io/offerings.html` without public
  prices or checkout routes.
- **CLI `decapod cloud`**: Adds `logout` (clears session state while preserving
  the enrolled device key) and `revoke [--all] [--device-id <jkt>]` (calls
  `AccountOperation::DeviceRevoke` when an active session is present and wipes
  local device key + session). `decapod cloud status` reports
  `device_key_present`, `device_jkt`, and `device_keystore` without exposing
  private key bytes or tokens. `CloudAuthStatus` adds `DeviceRevoked`,
  `KeyLost`, `MfaRequired`, `PaymentPending`, and `EntitlementDenied`.
- **Container credential config (`[workspace.credentials]`)**: Adds optional
  `git_transport`, `github_api`, and `propodus_cloud` fields on
  `DecapodProjectConfig`. `decapod workspace status` works under `backend = "cloud"`
  and emits redacted `credentials` capability readiness (`available`,
  `unconfigured`, `absent`, `expired`, `unauthorized`) without touching SQLite.
- **Database maintenance & owner repair (`[governance.db_maintenance]`)**:
  Adds optional `owner_repair_enabled` (default `false`) and `required_tier`
  (`read` | `write` | `owner`). `db.recover` requires merged canonical policy
  and `owner` authority on local stores (dump/reload via Dactyl on Linux,
  explicit typed `Capability` refusal on non-Linux hosts) and
  `propodus_repository_access_v1` + `owner_repair_v1` on cloud stores, where
  `OWNER_REPAIR_V1_SQL` transmits strictly the registered wire marker
  `SELECT propodus.owner_repair_v1($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)`
  inside `DactylBridge::atomic` (never server-internal SQL expansion).
- **Cloud todo & proof capture**: `todo claim`, `todo renew`, `todo yield`, and
  `todo done --validated` route through Dactyl without `RESOURCE_CUSTODY_PROFILE_UNSUPPORTED`.
  `todo done --validated` fails closed locally with `"proof-capture"` when
  candidate commit/evidence bounds are absent; when valid evidence is supplied,
  it submits `propodus_proof_acceptance_v1` `capture` (`status = "captured"`,
  `acceptance_supported = false`) and reconciles `outcome_unknown` through
  read-only `propodus_proof_acceptance_get_v1` `get_operation` rather than
  auto-replaying mutations. Typed HTTP/control denials surface distinct
  `CLOUD_ENTITLEMENT_DENIED` (`403`), `CLOUD_PAYLOAD_BOUND_EXCEEDED` (`413`),
  `CLOUD_QUOTA_EXCEEDED` (`429`), and `CLOUD_OUTCOME_UNKNOWN`.

## Workunit proof and continuity semantics (#1660)

Before full proof, use `govern capsule query --task-id <id> --workunit-id <id>
--scope interfaces --topic <topic> --write`, then attach its emitted task
capsule path using `workunit attach-state`. Creating a capsule does not itself
prove execution. A fresh workunit checkpoint binds the resulting context;
full validation and the canonical VERIFIED transition remain separate steps.

`record-proof --status pass` may retain an agent declaration about an existing
artifact. Success does not authorize `transition --to verified`; that operation
requires a current canonical full-validation record. Readback preserves the
unproven declaration without a validation epoch or producer reference.
After relevant trajectory changes, resume refuses the old execution binding.
Discarding obsolete passing declarations allows a fresh checkpoint and resume;
the explicit diagnostic fail marker used to discard a claim is not an
independently executed failed test. Historical journal entries remain intact.

A completed task-bound full validation with a not-ready judgment withdraws
current workunit verification through the existing journal. It clears the
current proof results, validation epoch and producer selector, downgrades
VERIFIED to CLAIMED, and advances the journal even if promotion had not yet
occurred. The event is `validation_not_ready`: it does not assert that every
check executed or failed. The journal reader recognizes this event kind while
retaining the same identity, manifest hash, record hash and predecessor checks;
the resulting CLAIMED snapshot must remain readable for repair. Partial CI-local
and preparation scopes do not have this authority. Earlier successful
observations remain historical records.

The executable negative control selects the native capture by its full check
identity (`inspect-source`), then requires an exited process with code 1 and the
expected assertion diagnostic. Canonical ordering places the independent
`inspect-second` check first; its successful result cannot substitute for the
required failure or be mistaken for evidence that the control failed to execute.

Fresh full proof under a renewed lease can restore VERIFIED. The implicit
workunit selector chooses the newest canonical success for the exact current
task contract and custody; every epoch, source, execution, input and workunit
subject check still applies. Generic `qa verify commit` inspection retains its
mixed-custody ambiguity error and requires explicit historical selection.

The split-store refusal now gives a bounded recovery path: preserve both stores,
claim a fresh task from the repository root, use a managed workspace sharing
the canonical runtime, reauthor its obligations and obtain new full proof.
This is not in-place store convergence or historical-proof authentication;
that migration remains unsupported.

## Config repair and accepted authority (#1771, #1776)

Configuration errors use `INVALID_CONFIG_SCHEMA` with the original parser
location/type/expected-value diagnostic and embedded repair commands. Supported
schema version is 1.0.0; root extension compatibility remains unchanged.
`data schema` and `rpc --op schema.get` expose their existing schemas without
config parsing or datastore/session mutation, including on malformed projects.
Ordinary mutations resume after a valid correction. Valid syntax alone never
grants exceptional permission. RBAC bypass keeps `proof_ready=false` and
`publication_ready=false`; unaccepted root policy proposals return
`RBAC_PERMISSION_DENIED`, and unresolved accepted sources fail closed.

## Conformance evidence boundary (#871)

The existing broker responsiveness assertion retains its ten-second limit for
the competing operation while optional preparation is blocked. Claim completion
after the explicit release is separately bounded and must still succeed; its
cleanup duration is not part of that competing-operation measurement.

`context.bundle.export`, `context.bundle.import`, `mentor.obligations` and
`assurance.evaluate` advertise `session_required=true`, matching existing
entry enforcement. This includes automatic acquisition; compatibility metadata
does not issue a session. Bounded `data.database.inspect` remains session-free.

Malformed `rpc --op ... --params ...` JSON returns nonzero with
`Invalid JSON parameters`, before project/session startup; it is never converted
to an empty compatibility request. Omitted parameters and explicit empty objects
retain their existing meaning. Valid requests requiring an unsupported extension
retain the `negotiation_refused` envelope; successful compatibility discovery
still grants no mutation, completion or publication permission.

Both RPC stdin framing and flag parameters reject duplicate decoded object
keys at every nesting level before startup. Escaped spellings of the same key
are duplicates; later fields cannot erase an earlier required extension.
Existing 32 MiB framing bounds and redacted inventory/maintenance diagnostics
remain. JSON syntax acceptance does not waive the strict negotiation schema:
unknown fields still return `invalid_params`. Supported optional operation and
extension fields can carry unknown identifiers; negotiation reports them as
omitted, preserving decoded Unicode identifiers. A focused
Python stdlib decoder and the actual Rust CLI execute the same malformed and
ordinary inputs; this is same-host differential parsing, not independent
producer trust or full foreign-client governance conformance.

The v1 manifest adds the existing reconciliation and state-read operations.
Reconciliation remains advisory and session-free; state reads retain their
existing session/workspace gates. Unknown RPC names now receive the existing
`unknown_op` envelope before startup, including in an uninitialized Git project.
Both stdin RPC and the HTTP adapter use that same local entry boundary. No
negotiation result or catalog entry supplies mutation permission.

`interop.manifest` retains its v1 wire shape and source coverage references.
`evidence.conformance_test` and `evidence.evidence_ref` identify source tests;
they do not attest execution, transport, binary identity or current applicability.
Built-in evidence is `not_run`. The Rust manifest validator refuses authored
`verified`/`failed` with `unobserved_conformance`, including known tests and
plausible references. Historical JSON remains deserializable without gaining
current assurance. No new execution producer, receipt import or authorization
path is introduced; actual observed conformance remains an unresolved contract.

## Internal source currency agreement (#1753)

The existing private config-only source policy now also governs version-only
entrypoint participation in the publication diff. No new option or public wire
field is introduced. Authorized canonical source headers remain unchanged when
generated metadata is already current. A generator upgrade still requires Docker
and manifest updates; disabled, foreign, ambiguous or invalid source policy keeps
the ordinary release-bound refresh rule and blocking diagnostics.

## Timestamp compatibility (#1755)

Task, KnowledgeEntry and Decision timestamps remain RFC3339 strings normalized
to UTC with Z and 0/3/6/9 fractional digits. Explicit observation timestamps keep
+00:00; Dactyl operation markers keep nine fractional digits and Z. Legacy SQL
UTC timestamps remain accepted at the Dactyl read boundary only. Expiry inputs
remain RFC3339 and invalid values still expire or require refresh; the separate
policy epoch-Z compatibility and command envelope wire format are retained.
The internal Rust model type is now `time::OffsetDateTime`.

## Admission and quarantine (#1747, #1748)

`workspace publish` and RPC publication carry completed live validation through
their existing readiness boundary. `PUBLICATION_PROOF_SUBJECT_CHANGED` rejects
a different repository, work branch, candidate or accepted base. Missing live
completion is `PUBLICATION_PROOF_MISSING`; changed current inputs or custody
remain blocking. A PR observed after creation can still fail admission:
`PR_CREATED_NOT_ADMITTED` identifies its URL and confirmed draft/closed quarantine
or an explicit unconfirmed quarantine. The publisher never reports successful
publication on this path. Rejection JSON is appended to the live external
evidence directory without rewriting historical successful proof. An admitted
result's existing warnings field states that admission does not authorize merge.
The wire shape of the existing publication result is unchanged.

When creating a GitHub PR, `workspace publish` and RPC publication accept
explicit titles and descriptions. For an omitted title, the publisher reads
the exact verified base-to-head range and requires one Conventional Commit
subject among its non-merge commits. A missing or ambiguous subject produces
`PR_TITLE_REQUIRED` with `--title` guidance before PR creation. An omitted
description uses that commit's body when present or a list of branch-only
commit subjects. A matching existing PR is reused without deriving metadata.

## Escalation admissibility (#1690–#1692)

Continuations may supply an omitted authority command and narrow an omitted
target; established scope cannot be replaced or dropped. This uses the current
token and budget. A newly admitted targeted human dependency reports
`progress: human_dependency`; repeated admitted questions do not gain progress.

Orientation's existing `--reflection` input and `mentor.obligations.reflection`
accept optional `escalation`: canonical plan intent, question, missing subject,
uncertainty class, investigation, optional resolution with exact source facts,
risks, constraints and optional authority command/target. Typed escalation uses
`decapod.reflection.v2` with `decapod.escalation.v1`; ordinary reflection retains
v1. Responses expose typed reasons, source identities, progress, targeted
challenges, token and remaining rounds. `human_escalation_permitted` is distinct
from a challenge and never supplies an approval. `completion_proven` and
`semantic_exhaustion_proven` stay false. Native completion and publication still
require independent current proof. `escalation_required` on an inference
capability gap is accompanied by `escalation_target: agent`.

## Required source-CI test selection (#1672)

`assets/tools/source_ci_profile.rs::{selected,commands,inventory}` includes
the existing recipe test inputs as selection dependencies: named core runtime
fixtures, CLI aggregate inputs including `tests/sqlite_maintenance.rs`, shared
`tests/common/*` and `tests/support/*` fixtures, and Bazel declarations. The
regression `required_test_source_changes_retain_the_complete_owning_recipe`
checks selection, unchanged complete command recipes and applicable required
inventory together. Unrelated documents stay unselected, and release-only
dispositions retain their existing contract. No new shard protocol or timing
guarantee is introduced by this coverage change.

## Custody and prerequisite diagnostics (#1661)

`workspace status` reports `can_work=false` when checkout custody is unproven.
`govern project-check --format json` remains usable after `init --no-git` and
reports `scope=project_prerequisites`, `publication_ready=false`, and no readiness
result. Full `validate` rejects that same non-Git directory with
`gate=workspace_protection` / `AUTHORING_CHECKOUT_UNVERIFIED`.
Task renewal and lifecycle operations update or retire their checkout binding
atomically; a second live binding is `AUTHORING_TASK_ALREADY_BOUND`.
`resource:<name>` overlap diagnostics identify the affected shared operation,
and occupied release/integration reservations yield `SHARED_RESOURCE_OCCUPIED`.

## Optional reflection on existing interfaces

`infer orientation --task-id <id> --reflection '<JSON>'` and
`mentor.obligations`' optional `reflection` parameter accept the same typed
request: task/submission ID, operation (`change|modify|update`), literal proposed
paths, optional expected token, explanation and evidence references. Existing
calls omit the extension and preserve their response contract. Responses add
`reflection` with `decapod.reflection.v1`, disposition
(`proceed|reflect|human_decision|blocked`), reason, one optional challenge,
token, context digest, round/remaining budget, terminal/execution-blocked flags,
next action and always-false completion proof. Challenges expose a stable ID,
bounded question, trigger, source references, investigation and binding flag.
`state.resolve` decision records add optional `knowledge` provenance.
The default round limit is three; one plan supports one current local task
continuation. Source/path/input limits fail explicitly. No new RPC operation,
authority hierarchy or persistence format is introduced.
The CLI requires an explicit matching outer `--task-id` for reflection. This
keeps its legacy orientation gates and the continuation on the same governing
task intent. An omitted or conflicting binding fails before recording a round;
the RPC continues to use the task ID in its typed reflection request.
The plan source hash identifies its contract projection: reflection receipts,
timestamps, approval state and measured phase/gate progress are normalized out.
Governing definitions remain bound, and execution checks still require current
approval and proof independently of a reflection disposition.

## Cloud initialization, continuation, and readiness (#1628)

The human's sole setup command is init; subsequent use belongs to the agent.
`decapod cloud login` starts/resumes managed sign-in and checks current access;
`--restart` explicitly replaces an expired, revoked or uncertain flow. The
existing init restart flag remains compatible. `CloudAuthDiagnostic` and cloud
TODO operation diagnostics add optional `authorization_url` (omitted when
absent) without changing their v1 schema identifiers. Agents share the link,
poll for up to five minutes and continue without waiting for a second chat
message. A pending `todo add` retains its exact original operation identifier
and arguments across login; authentication never certifies task creation.

`decapod init --backend cloud`, `decapod session acquire`, and ordinary cloud
TODO operations share `core::cloud_client::connect`. Missing custody starts a
bounded sign-in and returns non-success `onboarding_pending` with a validated
browser URL and headless resume instruction. A subsequent invocation polls once,
exchanges only when ready, persists the issued session, and asks the service to
confirm account completion. Init reports ready only after an authenticated
read-only task lookup confirms current repository access.

`action_required` describes a service-reported unresolved entitlement without
inferring price, payment, membership, or seat authority. `repository_denied`
propagates explicit access denial. `restart_required` preserves uncertainty
after an interrupted one-time exchange or rotation. The explicit
`--restart-cloud-signin` flag starts a fresh flow for this binding without
replaying its old exchange. Normal data failures do not trigger unauthenticated
retry, mutation replay, or local fallback.

`decapod cloud status` reports only private local phase, credential presence,
and expiry; its `server_readiness` remains `not_checked`. `--proof` on cloud
initialization prepares configuration only and does not synthesize sign-in or
claim readiness. The agent-owned `cloud login` command uses the same managed flow.
No new project provider, deployment, credential, price, or roster field exists.
The fixture-only origin requires explicit test mode and literal loopback HTTP.

The connector currently accepts a canonical repository routing assertion, not
an existing paid project ID. Selecting an account-directory project and binding
this checkout to that server ID needs a supported upstream attachment contract;
this client does not invent one or claim that SCM ownership or paid-project
attachment has been verified. Browser directory registration remains distinct.

The client consumes the exact published `dactyl-db 0.16.1` registry API;
current-candidate fixture execution remains required for the complete composition. Pending
secrets round-trip through its public Serde contract; authentication status and
code exchange return strings, and completion confirms the session handoff.
The caller retains its exact origin/repository/checkout binding and saved flow
deadline, and an authorized repository read remains the readiness requirement.
Lost responses to one-time mutations require explicit restart; a lost idempotent
completion response keeps the issued session and can be checked again.
The release-policy test binds the registry version and actual crate checksum.
Source-overlay integration results cannot be reported as package publication,
real PostgreSQL, hosted account enforcement, or full remote governance proof.

## Agent delegation and cloud authorization interface

Decapod is invoked by each contributor's coding agent in the repository.
Local `DECAPOD_AGENT_ID` labels and `[governance.rbac]` describe cooperative
identity and exceptional local grants only. Cloud `todo` calls use a
managed-Auth bearer, canonical repository binding, and backend-owned checks.
Client role labels, task-assignee strings and `actor_roles` cannot substitute
for that bearer or select a cloud privilege. The same agent command interface
serves owners, maintainers, contributors and contractors; no contractor-specific
human command is added.

Propodus alone resolves the effective `read`, `write`, `maintainer`, or
`owner` tier and enforces expiring direct user grants (including explicit
revocation over inherited group/team/org grants). Cloud claim/release/complete
must bind the acting authenticated principal independently from the
caller-supplied agent label. The protected two-principal service proof checks
both ordinary lifecycle concurrency and label impersonation. HTTP fixtures
show client composition only; local mode never falls back from a failed cloud
authorization. Merge readiness remains governed by the independently
configured publication and proof gates.

## Version reporting and migration inspection

`decapod system version` reports the installed binary version and existing
update guidance without reading configuration, acquiring a session, initializing
a datastore or migrating project state. It works in uninitialized, damaged and
unsafe-permission checkouts. Stateful commands retain storage permission
rejection and the first normal command still reports a pending migration.

`decapod system migrations --format {json,text}` (dispatched early in
`src/decapod/lib.rs::run_system_migrations_command` via `SystemCommand::Migrations`
in `src/decapod/cli.rs`) provides read-only, non-initializing, session-free
inspection backed by `src/decapod/core/migration.rs::inspect_migration_state` and
`MigrationInspectionReport`. It resolves `workspace_root`, `governance_root`, and
the active `decapod_root` (following the main repository `.decapod` from linked
worktrees via `find_governance_root`) and exposes `version_counter.json`,
`applied.json`, the compiled and on-disk `catalog.json`, `pending_migrations`,
`pending_legacy_databases`, `action_required`, `reason_codes`, and
`instructions` without creating `.decapod/data/`, mutating storage permissions,
opening SQLite locks, or consuming pending migration notices.

`MigrationReport::agent_instruction` in `src/decapod/core/migration.rs` carries the
resolved `decapod_root`, directs agents to `decapod system migrations --format json`
instead of raw disk reads, and prints resolved `applied.json` and `catalog.json`
paths so notices stay accurate inside governed worktrees. `decapod system doctor
check` in `src/decapod/plugins/doctor.rs` (`check_decapod_dir_for_store`,
`check_migrations`) likewise executes in non-initializing mode across worktrees
and reports pending or corrupt migration artifacts.

## Publication projection

`interop.project` validation reports expose `proof_judgment` alongside
`publication_ready`. Eligibility comes from `project_report_publication`.
A report that only sets `publication_ready` or `passes` stays ineligible.
A fresh pass with a non-empty head and a receipt digest can be `proven`.
Stale rules or verifier identity, a failed status, missing canonical state,
and a corrupt status stay distinct and are not publishable.

`state commit verify` requires the scope-record bytes and an expected root.
Omitting the root is an error, not a successful verification.

`state.resolve` remains the canonical snapshot. `judge_stored_verification`
re-hashes the files named by a verification row and binds that digest to the
snapshot. The row's status field is not accepted as proof. Governed-transition
decisions are appended to the `traces` stream that `decapod flight-recorder`
already renders. When the transition is not admissible and proven, that payload
includes `blocker_class` and `required_capability`. Those fields describe the
blocker. They are not an instruction to the harness.

`judge_completion_with_verifier` is the completion judgment plus an optional
list of isolation axes. An empty list preserves `judge_completion` and ignores
the envelope. `judge_verifier_integrity` checks each required axis against that
axis's evidence reference and checks `canonical_input_hash` against the
completion `inputs_hash`. `attest_capability` keeps observed support only when
the attestation carries a usable evidence reference and a current identity.
`admit_operation_surface` answers whether an operation class may write the
given paths. None of these functions is a new RPC, and none selects work. A
missing blocker class means the cause is unclassified. It does not mean
`state`.

## Claim scope acceptance

`todo add --scope 'paths:["src/a.rs"]'` declares the files an exclusive claim
coordinates. Distinct callers can claim disjoint files in the same canonical
repository; logical source overlap is coordination metadata rather than an authoring lock. Task custody and observed writable-checkout custody remain exclusive. The real CLI
regressions check both claim acknowledgements and subsequent `todo get` data.
Shared-claim acknowledgement preserves the existing primary assignment and
adds only secondary membership. Enabling the option solely in a worktree
must not affect the canonical datastore policy.

## Recovery replay comparison

### Commit-bound completion after merge

`decapod qa verify commit <full-candidate-sha>` inspects durable full validation
history in a local canonical store without creating a datastore, acquiring a session, changing task state
or refreshing the current workspace. Its historical result always declares
`publication_ready=false`; inspection is not a new validation run.
Cloud-backed historical task lookup and completion are explicitly unsupported;
ordinary cloud validation retains its existing behavior.

`decapod todo done <task-id> --validated --commit <full-candidate-sha>` requests
completion from that task's recorded full proof. The caller must retain the
original ownership lineage, the task contract must be unchanged, and the
candidate must have verifiable integration into the configured accepted branch.
This explicit mode uses the original plan and task binding instead of requiring
a new current-workspace plan. It never starts a current-workspace validation
child. Ordinary `todo done --validated`, batch recapture and publication retain
their separate fresh-proof contracts.

If the task is already done but lacks accepted verification, the same historical
command repairs its proof atomically while preserving completion time and task
revision. Missing proof, intent edits including edits later reverted, a new
owner or lease generation, incomplete journal history, unsatisfied dependencies,
and concurrent task changes leave task and proof state unchanged. The recorded
candidate and the observed integration are not interchangeable SHAs; validation
of the candidate is never reported as execution on the merge result.

The first integration observer reads the original accepted branch through public
GitHub HTTPS and requires its immutable objects to be available locally. Private
repository integration is explicitly unsupported by this transport; status
lookup remains local. Ordinary merges and fast-forwards use candidate ancestry.
Squash/rebase recovery requires an exact complete candidate tree in at most 256
accepted first-parent commits after the original base; patch similarity and
unrelated tree matches are insufficient. Renewing or reacquiring the task with a
new lease generation requires new proof. Repeated successful executions of the
same SHA may be selected only within one task contract and custody binding;
stored completion references retain the exact original record identity.

`qa verify recover` and per-task verification use the same normalized validation
report. Fresh execution paths and receipt IDs do not constitute material drift;
changed scope, policy, artifact content, epoch, target or verdict still does.
Persisted output hashes remain SHA-256 values. Baselines captured with the old
comparison can require one explicit supported recovery to refresh them. No
command flag bypasses proof, and atomic batch finalization is unchanged.

## Exact consumer source spelling

The `agent.init` reconciliation result must contain only `Justfile` when that
is the sole tracked spelling, even when APFS resolves `justfile` to the same
inode. The Rust CLI regression checks `discovered_sources` against the Git
index and retains `proof_status=not_run` and `merge_ready=false`: initialization
does not certify native readiness. No CLI flags or response schemas change.

## Optional basic-trust secondary claims

`[governance].allow_basic_shared_claims` is false by default. When enabled in
the main repository config, local shared claims by basic agents can join an
existing different primary owner. The operation records the config fingerprint
and asserted labels atomically with the ownership event. It does not grant
verified trust, authenticate an identity, authorize primary claims or waive
other gates. This option does not apply to cloud-backed claims.

## Historical verification recovery acceptance

## Local broker caller protocol

The internal Unix-socket broker request in
`src/decapod/core/group_broker.rs` uses protocol version 3. Alongside
request ID, arguments and an absolute queue/execution deadline, each request carries a canonical absolute working
directory and an explicitly allowlisted caller context. The broker leader honors
the caller's bounded `request.deadline_ms` (capped by `BUILD_TIMEOUT`) instead of
clamping `todo claim` or `workspace status|prune` control mutations to 15s
`CONTROL_TIMEOUT`. For `todo done --validated`, slow historical/QA verification
executes outside the exclusive group-broker lock via
`todo::prepare_validated_done_handoff` before broker dispatch, handing off a
mode-`0600` request-bound token that the brokered worker re-verifies against
canonical storage (`verify::consume_prepared_done_handoff`) before the short
transactional status commit. Agent identity, session,
task, correlation, causation, idempotency and claim-autorun inputs replace—not
merge with—the elected leader's corresponding environment. The child executable
is resolved independently of either working directory.

This internal protocol is not a new public task ownership or authorization API.
The ordinary CLI/session/policy checks still execute; request fields cannot grant
trust or approval. Missing or unrecognized caller fields fail validation rather
than inheriting the leader identity. The existing restricted local socket alone
transports the ephemeral session password; durable dedupe stores no credential.
Structured replay binding includes arguments, actor, working directory and
non-secret context, but excludes password rotation. Protocol mismatch fails
closed; no persistent daemon or alternate IPC transport is introduced.

The regression in `tests/group_broker.rs` requires two concurrent claim callers
to traverse the same elected leader and checks both returned and stored owners.
Unit coverage in `tests/unit/core/group_broker_tests.rs` checks replay separation,
rejected arbitrary environment keys and removal of absent leader credentials.
Current full publication proof remains required; these declarations are not a
substitute for the controller's authenticated test result.

## Native readiness completion artifacts

## Interface Overview

Humans supply intent and set merge and release requirements. Agents perform
work and invoke Decapod through finite CLI/RPC operations at planning, custody,
validation and publication boundaries. Repository state preserves continuity.
The public Buildkite reader admits only its source-bound artifact routes and
verified producer/content identities; diagnostics do not create execution proof.

Optional Laya input uses `validation-results.v3` through the shared production
projector. Intent, proof hooks, unresolved questions, contradictions, stop
conditions, phase gates and actual observations remain distinct. The complete
input must fit its existing 32 KiB and declared model bounds; inputs are never
selectively clipped to obtain an approval. Private replay validates deterministic
evidence before using that same builder but establishes no live custody.

`readiness_assessment::permits_decision` retains failed-proof dominance and
requires an affirmative, nonabstaining decision in required mode. Live callers
also establish freshness, accepted policy, runtime identity and existing human
authority. `ValidationReport` contains only the optional `laya_readiness` model
field; inactive evaluator aliases and compatibility DTOs are not public API.

## Reviewed native sequence interface

`native_proof::Invocation.following` is an ordered vector of explicit native
programs, arguments, working directories and environments, not a deserializable
command authority. It is omitted from serialization when empty, preserving
existing single-command invocation digests. The complete check is bounded to
64 commands. Every successor undergoes the same executable, argument, environment,
platform and recursion checks as the first command. Artifacts are verified only
after all commands succeed in their shared owned scratch directory.
`CheckDiagnostic.steps` retains each attempted step's exit/termination, duration,
output hashes and preparation/spawn failure. A changed later tool preserves
earlier execution diagnostics while making the check fail. These observations
remain execution evidence; they neither select the required graph nor override
missing platform or policy obligations.

`toolchain_digest_bounded` accepts the caller's remaining time and cancellation
while retaining the original 15-second/1-GiB measurement ceiling. Repository
proof seals retain the originating deadline and cancellation token; expired or
cancelled seals cannot authorize another measurement. The CLI subtracts native
discovery time before entering the readiness runtime. Declared invocation limits
remain stable across final re-selection; execution still uses the lesser of
that limit and the original remaining budget.

## Human and agent entrypoints

The separate scientific worker validates its own ephemeral nonce format locally (sha256: plus64lowercase hexadecimal digits). It does not call or expose the main crate's private model-installation digest helper. Candidate4cdcd25d native compilation rejected that cross-crate call with E0603 before any new test or model execution; repair preserves the abstraction boundary and leaves all receipt/acceptance checks intact. A canonical nonce detects malformed bookkeeping, not authenticated global ownership.

### CI-attested execution declaration

`proof.ci_attested.workflows` maps each supported workflow's native step keys to
the compiled required checks. Its optional `pipeline_trigger` declaration names
the finite `buildkite-gha-0.102.7` contract, exact workflow name and, when present,
the supported authored concurrency expression. The configured executor is trusted
to supply one keyless importer; metadata verifies its terminal success and actual
job UUID, not the plugin implementation. Derived concurrency gates and the reserved
bootstrap evidence identity are distinct from required logical validation checks.
Collection reads only build, complete steps and complete jobs metadata. It rejects
failed, retried, missing, duplicate or unexpected jobs and mismatched source/run
identity. Optional configured workflows are collected only when the compiled
catalog requires them. Exact accepted-target policy equality remains mandatory.

The activation PR uses an explicitly approved one-time direct-check and exact-CI
bootstrap review. It cannot report released-controller publication readiness for
its own new policy. Subsequent changes use the accepted policy and released
controller through ordinary validation.

Human setup is `brew install decapodlabs/tap/decapod && decapod init` in the
project (with Cargo `cargo binstall decapod` / `cargo install decapod --locked`
and Nix `nix profile install github:DecapodLabs/decapod` documented as secondary
options), followed by a task given to the person's coding agent. The README
keeps this path short. Operational commands belong in the agent contract and
agent documentation.

The human-facing README is a brief product overview: its existing visual layout
and section order make capabilities easy to scan, while the introduction
explains agent-owned engineering work. It distinguishes parallel owned tasks
from continuing one pull request in another tool. Validation stays in prose as
an agent responsibility; its optional remote execution applies to that phase,
not to Decapod as a whole. The README does not add operating instructions or
historical proof reports to the single-command setup path.

`CONTRIBUTING.md` gives human contributors the review expectations and project
layout. The agent contract and linked technical references carry the operational
workflow. Contribution guidance assigns build orchestration, verification and
repair to the agent, without requiring a human to expand credential permissions
or run a manual prerequisite suite.

Agents discover the installed interface with `capabilities`, ingest its command
contracts with `docs ingest`, and retrieve engineering guidance with
`constitution get` or constitution search. `docs` serves `docs/agent/`; the
Constitution supplies broader engineering doctrine. Version, capabilities,
Constitution lookup, and embedded documentation remain available when project
state needs recovery. Documentation ingestion can update an existing local
awareness marker; it is not an implementation or completion proof.

The project-check machine-contract gate validates the serialized capability
names and interlock codes from the declarations shared with the CLI. The
gate does not depend on container or registry availability. The public
`capabilities` command includes these runtime observations.

`eval --stdin --format json` accepts the complete incoming prompt. The agent
proceeds only after exit 0 and `status: allow`. A blocked result or nonzero exit
requires human review. This gate applies at startup and to each new prompt.

## Inbound Contracts

The CLI is the operational surface. `decapod rpc` provides Decapod-specific
JSON request and response envelopes over process stdin/stdout. The binary does
not currently provide an MCP server, MCP lifecycle, or MCP discovery. Future
adapters are separate contracts.

An RPC request contains `op`, `params`, a correlation `id`, and an optional
`session`; omitted parameters default to JSON null and omitted IDs are generated. The response includes `id`, `success`, a `receipt`, and
`allowed_next_ops`. Depending on the operation it also carries `result`,
`mandates`, `context_capsule`, `blocked_by`, `interlock`, `advisory`,
`attestation`, or `error`. A receipt records the operation, time, input/output
hashes, touched paths, and governing anchors. An operation receipt establishes
what that call recorded, not the correctness of the whole task.

## Failure Semantics

Blockers distinguish `missing_answer`, `missing_proof`, `unauthorized`,
`conflict`, `validation_failed`, `workspace_required`, and `protected_branch`.
Errors carry a code, message, and optional details. Callers inspect these fields
rather than infer domain error kinds from exit status:

- `0`: the requested operation succeeded within its reported scope
- `1`: a domain, validation, configuration, session, I/O, or storage failure
- `2`: CLI syntax rejected before execution
- `127`: the calling shell could not locate a command; this is not a Decapod
  domain error

The CLI, aliases, and RPC share their underlying execution gates. In particular,
a failed `validate.run` retains its structured response and returns nonzero.
Agents use the installed command contracts and schemas rather than inventing
operations or treating a listed next operation as approval to bypass its gates.

## Intent, authority, and context

The prompt, conversation, and explicit human clarifications establish request
meaning. An isolated workspace supplies the execution filesystem; a todo
supplies ownership and coordination. Entering a workspace does not erase the
agent's request context.

`infer orientation` exposes the goal, task binding, governed plan, allowed and
forbidden scope, relevant areas, proof requirements, known unknowns, decision
gates, and next action. `context.resolve`, capsule queries, and context bundles
carry selected project specifications and Constitution material with their
sources. A retrieved recommendation or advisory observation is not permission
to cross an execution boundary.

Project authority comes from `.decapod/config.toml` and `.decapod/OVERRIDE.md`.
Each registered override directive owns a fenced source body. Resolution
preserves nested Markdown and examples, removes the outer wrapper, and exposes
`directive_id`, `source`, `source_hash`, `body_hash`, `byte_count`, and
`precedence`. Duplicate exact directives, unclosed wrappers, and non-empty
unknown Decapod-namespaced directives invalidate the whole overlay. Empty
retired generated directives remain upgrade-compatible. Partial application
must not conceal ambiguous authority.

Project authority comes from `.decapod/config.toml` and `.decapod/OVERRIDE.md`.
Each registered override directive owns a fenced source body. Resolution
preserves nested Markdown and examples, removes the outer wrapper, and exposes
`directive_id`, `source`, `source_hash`, `body_hash`, `byte_count`, and
`precedence`. Duplicate exact directives, unclosed wrappers, and non-empty
unknown Decapod-namespaced directives invalidate the whole overlay. Empty
retired generated directives remain upgrade-compatible. Partial application
must not conceal ambiguous authority.

## Validation Rules System Interface

Decapod exposes the validation rules system through CLI, RPC, and configuration
interfaces.

### Configuration Interface

The validation rules system is configured through `.decapod/OVERRIDE.md` under a
dedicated `

## VALIDATION_RULES Overrides section. Each rule override uses a
fenced block with the rule ID as heading:

```markdown
### decapod.scope.authorized_paths
````markdown
severity: error
applicability:
  required_changed_paths: ["src/**"]
  forbidden_changed_paths: ["**/secrets/**"]
evidence_max_age_seconds: 43200
````
```

Supported override fields:
- `severity`: `advisory`, `warning`, `error`, `critical`
- `applicability`: `required_changed_paths`, `forbidden_changed_paths`, `task_types`, `ref_patterns`, `ci_only`, `local_only`
- `evidence_max_age_seconds`: Maximum age of evidence in seconds (0 = no limit)
- `requirements`: `required_evidence`, `required_evaluators`, `required_context`
- `remediation`: Override the remediation contract

Override eligibility is enforced per-rule:
- `NonOverridable`: Cannot be overridden (kernel invariants)
- `TightenOnly`: Can only increase severity or add constraints
- `ConfigurableOnly`: Can configure parameters but not disable
- `FullyOverridable`: Full override permitted

Invalid overrides (unknown rule IDs, duplicate definitions, malformed content,
unauthorized weakening of kernel invariants) cause validation to fail closed.

### RPC Interface

The validation rules system exposes the following RPC operations:

#### `validation.rules.list`
List all registered validation rules with their effective configuration.

**Request:**
```json
{"op": "validation.rules.list", "params": {}}
```

**Response:**
```json
{
  "success": true,
  "result": {
    "rules": [
      {
        "id": "decapod.scope.authorized_paths",
        "description": "All changed files must be within authorized scope...",
        "authority": "constitution",
        "severity": "error",
        "evaluator": "decapod.scope.validator",
        "effective_severity": "error",
        "override_eligibility": "tighten_only",
        "applicability": {...},
        "requirements": {...},
        "remediation": {...},
        "provenance": {...}
      }
    ]
  }
}
```

#### `validation.rules.evaluate`
Evaluate all applicable rules against the current context.

**Request:**
```json
{
  "op": "validation.rules.evaluate",
  "params": {
    "context": {
      "changed_paths": ["src/main.rs", "tests/test.rs"],
      "task_type": "feature",
      "git_ref": "refs/heads/feature/xyz",
      "is_ci": false,
      "evidence_artifacts": {
        "governed_plan": "sha256:...",
        "workspace_status": "sha256:..."
      },
      "validation_epoch": {...},
      "policy_fingerprint": "sha256:..."
    }
  }
}
```

**Response:**
```json
{
  "success": true,
  "result": {
    "rules_report": {
      "results": [
        {
          "rule_id": "decapod.scope.authorized_paths",
          "verdict": "pass",
          "severity": "error",
          "evaluated_at": "2026-11-05T18:23:31Z",
          "evidence_refs": ["governed_plan", "workspace_status"],
          "message": "Rule passed",
          "remediation": null,
          "policy_fingerprint": "sha256:...",
          "validation_epoch": {...}
        }
      ],
      "passed": 7,
      "failed": 0,
      "unverifiable": 0,
      "overall_verdict": "pass",
      "has_blocking_failures": false,
      "has_unverifiable_mandatory": false
    }
  }
}
```

#### `validation.rules.get`
Get a specific rule by ID with its effective configuration.

**Request:**
```json
{"op": "validation.rules.get", "params": {"rule_id": "decapod.scope.authorized_paths"}}
```

**Response:**
```json
{
  "success": true,
  "result": {
    "rule": {...},
    "override_values": null,
    "effective_severity": "error",
    "effective_applicability": {...}
  }
}
```

### CLI Interface

The validation rules are evaluated as part of `decapod validate`:

```bash
decapod validate --format json
```

The validation output includes a `rules_report` section in the JSON output:

```json
{
  "status": "failed",
  "rules_report": {
    "results": [...],
    "passed": 6,
    "failed": 1,
    "unverifiable": 0,
    "overall_verdict": "fail",
    "has_blocking_failures": true,
    "has_unverifiable_mandatory": false
  }
}
```

Verbose output (`-v`) includes per-rule details with remediation contracts.

### OVERRIDE.md Integration

Project-specific rule overrides are declared in `.decapod/OVERRIDE.md` under a
dedicated `

## VALIDATION_RULES Overrides section. Each rule override uses a
fenced block with the rule ID as heading:

```markdown

## VALIDATION_RULES Overrides

### decapod.scope.authorized_paths
````markdown
severity: error
applicability:
  required_changed_paths: ["src/**"]
  forbidden_changed_paths: ["**/secrets/**"]
evidence_max_age_seconds: 43200
````
```

The OVERRIDE.md parser validates:
- Known rule IDs only (unknown IDs fail closed)
- No duplicate rule definitions
- Well-formed TOML within fenced blocks
- Override eligibility respected (NonOverridable, TightenOnly enforced)

### Applicability and Context Awareness

Rules declare applicability conditions. The registry only evaluates applicable
rules based on:
- Changed paths (required/forbidden patterns)
- Task type (feature, bugfix, refactor, docs, test)
- Git ref patterns
- CI vs local execution context

Custody rules (`task_ownership`, `workspace_isolation`) only apply to governed
agent workspaces with active task claims. They do not apply to:
- Detached/post-merge validation contexts
- Consumer repository validation
- Release/post-merge validation contexts
- Fixture/test validation contexts

### Remediation Contract

Every blocking rule result (FAIL or mandatory UNVERIFIABLE) includes a structured
remediation contract:

```json
{
  "error_code": "SCOPE_VIOLATION",
  "violation_description": "Changed files exceed authorized scope",
  "expected_condition": "All changed files within declared scope",
  "observed_condition": "Files outside authorized scope modified",
  "affected_paths": ["src/secret.rs"],
  "required_steps": [
    "Revert changes to files outside authorized scope",
    "Request human approval for scope expansion"
  ],
  "autonomous_remediation_permitted": true,
  "human_authorization_required": false,
  "evidence_for_revalidation": ["governed_plan"],
  "related_rules": ["decapod.scope.file_touch_budget"]
}
```

Agents must follow the remediation contract and revalidate. Kernel invariants
cannot be waived by candidate-controlled policy changes.

## Current-evidence recovery for historical completion claims

`plugins::verify::VerifyCommand::Recover` accepts repeated `--artifact TODO_ID=FILE`
inputs when an unverified completed task lacks a usable file baseline. Inputs
must name tasks in the recovery batch and readable current files; no implicit
AGENTS.md substitute or historical CI receipt is imported by this batch path.
`prepare_recovery_captures` collects file hashes and the active validation epoch
before validation, rejecting missing per-task inputs and additional proof
obligations that cannot be established by the validation-only capture contract.
Relative artifact paths use the same task-aware lookup during capture and replay:
the invoking checkout takes precedence, then the owning task workspace is
consulted. Replay still requires the stored content hash to match; a missing or
changed artifact is not accepted as proof.

`refresh_batch_baselines_with_captures` requires a genuinely passing current
snapshot, checks the original task and proof projection under the write
transaction, and rechecks captured file bytes and epoch before inserting pending
proof. It preserves completed task status, timestamp and revision, and records
previous proof fields plus the explicit fresh-current-material provenance in the
append-only recovery event. `finalize_recovered_batch` remains the sole batch
promotion boundary after final validation and every task's artifact checks.
A pending or failed capture is not verified completion; a newer task, baseline,
file or epoch invalidates the attempt. Existing proof plans containing additional
obligations are not downgraded by supplying new files.

The required regression surface in `tests/unit/plugins/verify_completion_tests.rs`
includes multiple completed tasks without proof rows, missing/foreign artifact
inputs, extra proof obligations, failed snapshots, changed files, concurrent task
revision changes, pending final failure, retained completion history and atomic
successful promotion. These are authored tests until exact-candidate validation
executes them; source review alone is not passing proof.

The candidate-binary regression in `tests/verify_deadlock_regression.rs` also
invokes the real recovery CLI for two completed tasks lacking proof rows. With
explicit current artifacts, an independently unapproved plan still fails actual
child validation; recovery must preserve task status, completion timestamp and
revision without creating evidence or pruning either task. This failure-path
coverage does not establish successful full-native CLI recovery or publication
readiness. The Tokio lock repair changes only the runtime package version and
checksum, not this interface or its evidence-admission obligations.

Recovery guidance is an agent/harness error contract, not a human command
checklist. Epoch drift and aggregate missing-proof errors direct the agent to
non-reopening batch recovery with explicitly selected task-bound current files.
A failed scoped child validation emits `VALIDATION_CHILD_FAILED` via
`src/decapod/plugins/verify.rs` (`extract_safe_validation_diagnostic` and
`SafeValidationDiagnostic`). Rather than relying solely on a 1 MiB raw-byte
substring scan, `extract_from_validation_json` inspects structured JSON child
reports up to 16 MiB (`gate`, `readiness`, `report`, and `scope`) to surface
bounded canonical `stage` and `scope` fields plus compile-time allowlisted
labels from `SAFE_BLOCKER_LABELS`, unwrapping nested `READINESS_BLOCKED` /
`Cannot publish:` / `AUTOREMEDIABLE_VALIDATION_ERROR` / `Rule` wrappers via
`extract_labels_from_structured_text` while prioritizing specific blocker codes
over generic `READINESS_BLOCKED` within the `< 1024`-byte ceiling. Unstructured
output and `stderr` fall back to token-boundary matching capped at 1 MiB per
stream so prefix collisions (such as `LAYA_READINESS_BLOCKED`) and untrusted
`notes` or arbitrary message suffixes never emit spurious labels. When `--json`
is passed to `qa verify recover` (`run_recover_cli`) or `qa verify regen`
(`VerifyCommand::Regen`), `emit_recovery_failure_json` prints the structured
error payload (`phase`, `stage`, `scope`, `labels`, `output_hash`, and bounded
`diagnostic`) before returning the existing fail-closed error, noting that
unscoped `decapod validate --format json` may stop earlier at
`PROOF_HOOK_FAILED`. Unknown failures retain the supported
`decapod validate --format json` diagnostic and original-command retry route. Raw
child messages, paths, URLs, environment values, task titles and credentials are
never forwarded by this diagnostic. Labels and JSON error fields are diagnostic
observations only, never acceptance, approval, or proof. Initial/final recovery
and `regen` failures preserve historical/unverified or pending states without
writing `task_verification` passes or altering task revisions.
Humans may initialize Decapod; execution and recovery instructions target agents.

## Sessions, tasks, and workspaces

Most mutations require an active repository-local session. Local session
credentials establish custody and correlation; they do not authenticate a model
provider or human principal. Cloud authentication credentials are separate,
machine-local material. Session records and credentials must not become tracked
project content.

Todos have durable IDs, lifecycle state, and explicit ownership. Exclusive
claim mode takes the assignment; shared mode joins as a secondary owner. Claim,
yield, handoff, heartbeat, and completion use governed operations. Conditional
status changes distinguish success, not-found, and conflict, and emit their event
only when the state transition wins. External trackers may remain the
organizational system of record; they do not replace Decapod execution claims.

Captured task verification artifacts include `task_id` and `task_revision`.
A passing legacy record without this binding, a malformed binding, or a different
task/revision projects `validation_status: stale`; a done task then projects
`status: blocked`. Dependency admission and completion reject that evidence.
Proof references remain historical references rather than renewed permission.
`qa diagnose` recommends `decapod qa verify regen <id>` for stale binding;
`qa verify --stale` includes revision drift as well as age. The `--stale` flag
is global and applies to every `qa verify` subcommand, including
`qa verify recover --stale`: it lists stale done tasks (with
`last_verified_at` and `verification_policy_days`) and returns without
running any child validation (#1527). Closing a task via `todo done` without
`--validated` records `verification_status: "CLAIMED"` and actionable `remediation`
pointing to `todo done <id> --validated --commit <sha>` when a full,
non-target-scoped `validation.completed` record decodes cleanly and passes
canonical task-journal custody replay (`validation_history::latest_candidate_for_task`
via `todo::check_validation_binding_on_conn` with `allow_lifecycle_progress = true`),
or to `qa verify regen <id>` and `qa verify recover --artifact <id>=<file>` for
fresh evidence (#2142). When no custody-intact historical candidate qualifies
(such as after same-generation session cleanup and reclaim interruptions),
`missing_artifacts_remediation` omits the stale historical-commit command and
`PROOF_HOOK_FAILED` states that historical completion requires an integrated
validation record and an intact recorded task custody chain. The historical
completion command still verifies the integrated candidate and actor. `PROOF_HOOK_FAILED` and
`verify_target` surface the same self-service recovery paths, and `qa verify regen <id>`
enters `VerifyingTodosGuard` around its baseline capture so regenerating proof for
an unverified `done` task cannot self-deadlock on its own `CLAIMED` entry. Explicit
recapture runs real validation before binding new evidence. Batch recovery first
leaves its refreshed evidence `CLAIMED` and requires per-task and aggregate proof.

`STALE_TASK_VERIFICATION` reports a task or verification baseline changed while
verification was running. The stale result is discarded without replacing the
newer evidence. Inspect the current task and rerun verification or recapture.
Strict revision binding also invalidates proof after custody changes such as
release or owner edits; comments alone do not change task revision.

`workspace ensure` requires a claimed task and creates or reuses a matching
isolated workspace. It starts from committed source, preserves dirty root files
and the root index, and never imports uncommitted root changes implicitly.
Existing destinations require verified ownership, Git registration, and branch
identity. Unknown or symlinked destinations fail with preservation guidance.
`root_isolation` metadata describes this separation; it is not permission to
copy root material. `workspace status` is bounded observation and does not run
validation or refresh specifications.

A committed claim is acknowledged before optional container preparation. The
preparation runs outside broker/datastore locks; its failure is a warning on the
successful claim, not a rollback of ownership. A durable request-bound receipt
prevents automatic duplicate launches. `DECAPOD_CLAIM_AUTORUN=0` disables this
optional preparation. Interrupted preparation requires supported workspace
recovery before an explicit retry.

`TODO_PROJECTION_MISSING` means the selected control plane lacks the expected
coordination projection. It reports `kind: coordination_projection_missing` and
`execution_ready: false`; it is distinct from missing human intent and from a
storage read failure. Preserve the request, inspect the original claim and
workspace through Decapod, resolve ownership or store selection, and rerun the
execution gate. Never manufacture a duplicate task or copy a database to hide
this discrepancy.

The explicit local transfer commands preserve an original standalone task:
`todo transfer export --id <id> --to <receiver> --output <absolute-private-file>`
requires an actual yield by the source actor and seals source mutation.
`transfer recover --id <id> --transfer-id <id> --output <new-private-file>`
recovers identical bytes after interrupted publication. Recovery selects the
immutable export event by task and transfer identity instead of recapturing the
entire subject journal. The canonical event read enforces its existing 8 MiB
record bound before payload materialization, and recovery revalidates the
repository, exporter, task, transfer, envelope and artifact digest bindings.
Successful exports at the 4,095/4,096-event boundary remain recoverable after
the export/checkpoint append and after later comments. This does not relax the
4 MiB artifact or 4,096-event historical-bundle limits.
`transfer import --input <absolute-private-file> --expected-digest <sha256:digest>
--accept-source-transfer` requires a trusted source handoff, the same GitHub
origin and intended receiver, fetched source commit and absent local authority.
The `decapod.task-transfer.v1` artifact is bounded to 4 MiB and 4,096 subject
events. Sessions and unrelated tasks are excluded. Export supports only yielded
tasks without shared owners, parent/dependency edges or incoming relationships.
Import returns `execution_ready: false`; it neither claims the task nor imports
current-machine proof. `TODO_PROJECTION_MISSING` remains blocking until the real
import, claim and applicable execution gates succeed.
The source seal assumes all cooperating writers use a supporting controller.
An older executable, privileged database writer or disconnected copy can ignore
that fence; the artifact does not establish an online exclusive-ownership lease.

Cleanup requires ownership evidence. Task-like names, old timestamps, and an
empty inventory from a different container engine do not establish permission
to delete. Managed invocation receipts bind the exact path, directory generation,
lease, and creating runtime; uncertain resources are preserved for review.
Workspace/control subprocesses have a 15-second deadline and image builds a
600-second deadline, with bounded output and owned-child termination/reaping.
A timeout does not prove that a task, branch, or container is absent.

`container run` reports `workspace_cleanup` in successful summaries: `removed`,
`preserved_by_request`, `preserved_unsynced_branch`, `preserved_unexpected_head`,
`preserved_hidden_index`, `preserved_unreturned_refs`, or
`preserved_dirty_workspace`. Failed executions retain their failure status and
workspace path; runtime termination retains files after invocation-owned runtime
cleanup. `--keep-worktree` adds an unconditional retention request. Git inspection
errors report `container_workspace_status_unavailable`; finalization failures
report `container_workspace_finalization_failed` with the underlying diagnostic
and retained path. Foldback rejects divergent host history without forcing it.

`--push` publishes the returned branch only after successful execution. `--pr`
uses the common governed workspace publisher on the clone, including full
readiness and verified draft-PR creation/reuse; its result appears as
`publication` in the summary. Combining `--push --pr` does not cause a separate
unvalidated push. Publication precedes final foldback because the publisher may
commit checkpointed material. Publication failure retains the clone; repair the
reported gate, then run `decapod validate` and `decapod workspace publish` there.
A failed command never invokes either publication action.

`--local-only` cannot combine with `--push` or `--pr`; the shared boundary rejects
that conflict before starting a runtime or creating a clone. Omit the publication
flags to retain local work, or omit `--local-only` to return the actual candidate.
An explicit `--pr-base` differing from the configured governed publication target
returns `container_publication_base_mismatch`. Align the intended configuration,
review the accepted target and revalidate from the retained workspace rather
than silently publishing against another base.

## Governance and living specifications

`.decapod/governance.json` is the sole tracked governance document. Its plan,
trajectory, claims, validation, and optional decision-provider sections share
normalized intent and epoch state. Agents update them through CLI/RPC in
work-sized batches: intent and scope, claims and proof hooks, work and evidence,
then validation and checkpoints. Unchanged semantic updates are no-ops.

Fresh governed branches receive a task-bound DRAFT plan without inherited
completion claims or validation receipts. Repeated initialization and branch
renames preserve the active journal. Explicit `begin-pr` verifies acceptance of
the previous work before resetting it; unarchived work, ambiguous task/base
identity, and conflicting authorities block replacement. Unresolved obligations
survive until explicit evidence-bound resolution. Accepted history stays in Git.

A current-PR claim has a statement, falsifier, status, and proof references.
Health Engine runtime claims remain a separate datastore surface. A trajectory
records intent, boundaries, assumptions, inspected/modified files, commands,
checks, and typed loop attempts. Verification passes require non-empty proof
references; failed verification requires feedback. Attempts start at 1 and are
contiguous. Event or improvement records do not apply their mutation proposals.

`govern artifacts checkpoint` binds staged material and semantic inputs before
a commit. `verify-checkpoints` checks the immutable range, including merges and
the exact head; `--target-base` can identify the accepted target separately.
An existing checkpoint ID is immutable within the active PR. The checkpoint
mutation returns `GOVERNANCE_CHECKPOINT_ID_CONFLICT` without saving if its summary,
normalized proof references, or current material digest differ. An exact retry
returns the current document without a write, including after committing the
original checkpoint. Changed material requires a new ID; historical verification
remains an independent publication gate.
Checkpoints do not substitute for tests, human decisions, or missing earlier
checkpoints. `review-spec` binds contract review to current code and authored
INTERFACES, ARCHITECTURE, and SECURITY hashes. `requires-decision` remains open
until the explicit resolution surface records a human decision reference and
rationale; that record does not authenticate the human or prove semantic truth.

Agents directly author semantic prose in `.decapod/managed/specs/*.md` inside
their isolated workspace. Generated attestations, capability blocks, overlays,
fingerprints, and manifests remain CLI-owned, as does all other machine-owned
control-plane state. Supported refresh is `rpc --op specs.refresh` or
`validate --refresh-specs`; there is no top-level `specs.refresh` command.
Refresh preserves authored content and refuses `SPEC_REFRESH_AUTHORED_CONTENT_LOSS`
before writing any specification or manifest. A material authored change remains
required where the publication profile requires living-spec proof.

## Data Ownership

Application persistence crosses the Dactyl-backed facade. Decapod owns domain
schemas, conditional mutations, event identities, migrations, and policy;
Dactyl owns physical execution, access mode, typed results, and maintenance.
No raw SQLite connection or alternate driver is an application interface.
Read-only callers do not perform schema writes or migration repair.

The local backend uses the canonical `.decapod/data/decapod.db`. Shared workspace
lookup resolves its owning control plane rather than creating a divergent task
store. Local physical connection factories hold shared lifecycle guards;
maintenance takes exclusive access, and contention reports `STORAGE_LOCK_TIMEOUT`.
An attempted shared-to-exclusive upgrade reports `STORAGE_LOCK_UPGRADE_BLOCKED`.
Locks are descriptor-owned and
released by the operating system, never deleted based on age. This coordinates
cooperating Decapod processes, not arbitrary external SQLite clients.

State and its canonical event commit together at the local transaction boundary.
Event replay with the same identity and content is idempotent; divergent content
fails with `EVENT_ID_CONFLICT`. Canonical streams and projections live in the
datastore. Legacy JSONL and split databases are migration inputs, not parallel
runtime authority. Migration is lossless, bounded, and idempotent; conflicting or
malformed evidence blocks rather than being silently discarded.

Runtime continuity is exposed through the existing domain commands. Task journal
commands require the local backend; cloud selection fails closed without a local
fallback. Workunit mutations require an initialized local runtime; missing or
partial policy tables fail before journal mutation. Verification returns a nonzero
exit status for projection conflict:

- `todo journal checkpoint` captures an explicit current-state baseline;
  `todo journal verify` checks the journal without restoring state;
  `todo journal restore --expected-current-digest <digest>` requires the observed
  live projection precondition and refuses divergent authority
- `todo journal checkpoint --accept-historical-gap <task-id> --accept-historical-gap <other-id> --reason "<reviewed rationale>"` accepts multiple reviewed historical uncheckpointed suffixes (#1534, #1581). Every selected task must have a checkpoint head and a real suffix. Duplicate IDs, unrelated gaps and unrelated divergent projections block the operation before mutation. One broker transaction records a `task.journal.gap_accepted` event and a new transition checkpoint for every accepted task; on failure nothing commits. Historical events remain intact; the reviewed reason and `todo.journal.repair` permission in the main repository's `[governance.rbac]` are mandatory.
- `validate --bypass-validation --bypass-reason "<reviewed exception>"` requires a separate `validate.bypass` role, records `validation.bypassed` with `proof_ready=false` and `publication_ready=false`, and never satisfies QA replay, CI, or publication. Ordinary `validate` still executes mandatory checks. `[laya] mode = "disabled"` is the default, with required mode acting only after deterministic proof.
- `govern workunit checkpoint --task-id <id> --operation-id <id>` records a
  versioned checkpoint; optional `--expected-generation` fences a known head
- `govern workunit journal-status --task-id <id>` reports integrity and projection
  consistency; `recover` restores exact journaled manifest bytes
- `govern workunit resume --task-id <id> --operation-id <id>` verifies current
  execution authority before recording continuation; it does not run work or
  reissue proof, and accepts the same generation precondition as checkpoint
- `govern trajectory checkpoint --run-id <id> --checkpoint-id <id>` captures
  current source, task custody and policy, with repeated `--approval-id` references
- `govern trajectory verify-resume --run-id <id> --checkpoint-id <id>` checks
  continuation without changing the recorded checkpoint or granting approvals

Operation identifiers bind immutable requests. Identical replay is idempotent;
a changed request must use a new identifier and a valid predecessor. Missing,
unsupported, corrupt or contradictory history is a typed blocker. A migration
baseline states that earlier history is incomplete. Neither projection recovery
nor a baseline grants a lease, approval, successful check, or current proof.

`data db verify` reports healthy, unavailable, locked, corrupt, or unsupported
integrity results without repairing them. Backup produces a verified standalone
snapshot. Recovery is an explicit operator-selected archive-and-reload action
requiring writer quiescence. `data broker verify` checks audit lifecycle, not
physical database integrity. Orphan audit repair previews the exact event,
requires a stopped writer and a reason, rejects recent/future/completed targets,
and appends an idempotent abandonment acknowledgment while retaining
`original_outcome: unknown`. It neither retries the original mutation nor proves
the database healthy.

## Validation, publication, and completion

`validate` outside CI is the complete current-workbranch readiness boundary.
It binds the exact candidate, accepted target, source and governance material,
reviewed workflow definitions, toolchain, and complete applicable check matrix.
`govern project-check` is a bounded prerequisite check and cannot establish PR
readiness. Under `GITHUB_ACTIONS=true` or `BUILDKITE=true`, public validation runs
bounded local gates, reports `scope=ci_local` and `publication_ready=false`, and
never submits or waits for its own preflight.

Readiness reports expose `agent_guidance` for the validation phase: agent
ownership, the plain validation entry command, the next action, and the
conditions that require human input. Reconciliation repair tasks expose `owner`
and `resume_command`. These fields steer the agent; they do not change the
readiness verdict, grant authorization, or replace execution evidence. Missing
build/test configuration and unsupported adapters remain explicit blockers.

For supported remote execution, validation captures an accepted executor R
independently from candidate source H. Versioned preparation and execution
custody bind R’s revision, tree and profile closure separately from H’s actual
execution revision and tree. The required graph and final verdict remain in the
installed controller. Authenticated artifact-only workers inherit the measured
R executor through their verified preparation dependency.

`CONTROLLER_CONTRACT_UNSUPPORTED` distinguishes a reviewed inventory from a
carrier, protocol or accepted executor the running controller cannot admit. Its
`next_action` is `obtain_supported_controller`, and readiness remains false.
Repeating validation with that controller, changing the declaration or building
manually cannot repair this incompatibility. The current runtime does not
bootstrap a replacement controller or accept a candidate's own readiness claim.

Without either remote preflight flag, strict source preflight selects native
execution (`ProjectProofConfig::uses_remote_preflight() == false`).
`proof.validation_buildkite_preflights=true` selects Buildkite, and
`proof.validation_github_actions_preflights=true` selects authenticated GitHub
Actions execution when that strict carrier is independently accepted on the
target (`ProofConfiguration::verify_source_ci_authority`). Setting both remote
flags together, combining GitHub Actions preflight with `ci_attested` or
`repo.pr-readiness.v1`, missing accepted dual-root support
(`GITHUB_SOURCE_CI_EXECUTOR_UNAVAILABLE`), or candidate-selected carrier drift
(`GITHUB_SOURCE_CI_POLICY_NOT_ACCEPTED`, `SOURCE_CI_PROVIDER_NOT_ACCEPTED`) fails
closed. GitHub Actions collection uses configured official GitHub access and
binds workflow path, logical job, matrix, run, attempt, and archive identity
before admitting measured execution; `init_reconciliation::inspect` and
`intent_reconcile::selected::admission` treat both remote flags uniformly via
`uses_remote_preflight()`. Unknown profiles, unavailable adapters, and unreconciled
source contracts fail explicitly.
The remote route pushes or reuses the exact existing workspace branch, executes
its project checks remotely, and verifies authenticated build, attempt, artifact,
and final source/target identities. It does not run duplicate local prerequisites,
create a temporary branch, or treat GitHub Actions results as Buildkite proof.
Configured validation does not ask the human for a separate local approval to
push that checked work branch. The bounded validation push authorization does
not grant permission for unrelated Git writes, merges, releases or deployments.
Existing authorized provider access is required; denial does not authorize
credential installation or fallback.

Snapshot preparation/resume is a private evidence handoff on that same branch.
Preparation remains non-ready. Resume reconstructs source/tree/target identity
and rechecks actual provider evidence. Adoption cannot assert a different source
commit into validity; a changed host object identity requires checkpointed source
and a fresh handoff. Publishing rejects adoption arguments. The transport does
not claim compatibility with a separate `bk preflight` command.

Branch pushes may precede readiness. PR creation, including draft creation, waits
for converged intent, mergeability, and full exact-candidate proof. Material,
history, target, policy, workflow, or toolchain changes invalidate earlier proof.
`workspace publish` independently enforces this boundary, performs a normal
non-forced push, and verifies remote head/base and the complete PR material.
It reports `remote_verified`, `pr_verified`, and warnings separately. Confirmed
push with incomplete PR verification returns `PUBLICATION_INCOMPLETE`; an
ambiguous push acknowledgment remains an unknown outcome. Reconcile and retry
idempotently without destructive rollback.

Workunit states are `DRAFT`, `EXECUTING`, `CLAIMED`, and `VERIFIED`. A `VERIFIED`
workunit requires passed proof-plan gates. Verified completion binds task, intent,
specifications, proof plan/results,
context capsule, repository identity, and validation epoch. `passed`, `failed`,
`partial`, `unavailable`, and `no_checks_run` remain distinct. A claim of completion
is not evidence, and no checks produce an unsupported verdict. Portable evidence
retains source identity and artifact digests; the receiving repository makes its
own acceptance decision.

The CI context action exposes a required boolean `no_change` disposition. It is
true only after an explicit created push with an exact zero before value names
an ordinary branch whose head equals the captured accepted target. Missing or
malformed event data, unavailable base history, dirty or hidden source, and
unrelated heads fail verification. Consumers must not infer this disposition
from a release-looking branch name or equal caller-supplied IDs. Constitution
schema validation runs for both dispositions; only real ranges use candidate
custody. Full validation and measured receipt APIs still reject equal endpoints.

## Obligation and HealthEngine verification

`obligation verify --id` prints its structured current derivation and returns a
nonzero exit when the obligation is unmet. `obligation validate-graph` prints the
whole graph result and exits nonzero for any unmet node, cycle, or missing
endpoint. `dependency_errors` exposes dangling edges; `total_edges` counts raw
stored edges. Malformed requirement arrays are errors, never empty proof lists.
`get` and `list` retain the stored status field for compatibility; that projection
cannot authorize readiness.

`obligation complete --id --commit` records a completion attempt using a nonempty
root and prints current readiness. It does not assert `Met`; missing IDs or empty
roots fail. Full validation rechecks recorded roots and legacy `met` projections,
including their transitive evidence, while unattempted open obligations remain
backlog. A public whole-graph check intentionally asks about every node.

Health claim references resolve an exact ID first, then a unique subject alias.
Duplicate subjects return `HEALTH_CLAIM_AMBIGUOUS`; a storage failure is not
reported as a missing claim. `govern health get` may refresh the advisory cache,
but obligation verification does not depend on that refresh. These behaviors are
implemented in `core/obligation.rs` and `plugins/health.rs`.

## Outbound Dependencies

Physical SQL execution remains behind Dactyl. Optional cloud storage uses the
selected Propodus/Supabase contract with server-derived authorization and no
fallback to local authority. Git supplies repository identities and versioned
artifacts. External executors supply source-bound proof only under the configured
provider policy; an unavailable provider remains an explicit blocker.

Laya model assets are immutable, pinned external artifacts. Explicit setup
verifies the private cache and optionally registers a native runtime and CPU
companion. Merely enabling `--laya-decisions` does not download assets or prove
that inference works. Required Laya policy and installation bindings are checked
again before final readiness. Runtime-registration version 2 requires explicit
re-registration of older local bindings, preserving files on refusal.

## Compatibility Matrix

Compatibility is established by the exposed operation and versioned data
contract, rather than by an agent's chosen provider or harness:

- CLI and process JSON RPC use the installed command schemas and the same gates
- Storage context version 1 separates local and authenticated cloud targets;
  unknown versions fail before I/O
- Native and Buildkite readiness implement the reviewed required profile;
  missing platform or provider capabilities remain blockers
- Local handshake declarations provide tamper evidence without authenticated
  provider identity; MCP and other planned adapters are not current binary APIs
- Cloud task completion and local verified completion remain distinct while the
  cloud contract lacks proof-capture support

## Local storage-owner transport (opt-in)

`DECAPOD_STORAGE_OWNER=1` enables the foreground owner for an elected group
broker. Default routing remains unchanged while this transition is validated.
The owner uses a confined local Unix socket derived from the canonical datastore,
with a versioned, bounded-frame protocol. Long paths use a hashed private UID or
explicit shared GID directory under /tmp; the same endpoint serves all worktrees. This is an internal cooperative-local
interface, not a new remote database service or authentication boundary.

An Open frame binds the canonical database path, access mode, and immutable
caller metadata to one lease. Session passwords are excluded. SQL parameters
retain their original types, including integer versus real and blob values.
The owner serializes leases, not individual statements, so BEGIN through
COMMIT/ROLLBACK cannot interleave across callers. Read-only leases are enforced
by the server and cannot use Read messages to disable query-only protection.
Temporary objects are removed at lease release, and connection configuration,
attachment, connection-local result counters and unsupported controls are rejected.

No operation is replayed after an uncertain transport outcome. Failure before
any owner connection exists may use the existing local path; accepted but
unanswered protocol traffic does not authorize local fallback. Closing or
losing a lease rolls back unfinished work. Normal foreground shutdown sends a
drain signal while retaining its lifetime pipe, stops new leases, and allows an
established lease up to five seconds to finish. It then reaps or kills/reaps the
supervised worker. Actual pipe EOF terminates the worker immediately, including
during SQL. The endpoint is removed after worker exit.

The #1476 regression retains the original two-agent legacy case and adds eight
owner-path agents in distinct Git worktrees. It must assert each caller's returned
and persisted assignee and traversal through one elected leader with one physical
owner opening. Additional fixtures cover twenty concurrent mutations, eight-way
exclusive-claim collision, disconnect after execution with another queued request,
unknown outcomes without replay, long paths, and parent loss during SQL with
rollback recovery. Socket-probe skips cannot pass owner acceptance. These tests
and required configured validation remain evidence obligations, not assertions
of completed platform qualification.

Group-broker protocol 3 persists an UNKNOWN receipt before command launch.
Same-ID retrieval is bound to the original caller and never relaunches a started
request; missing acknowledgement requires inspection, not a new request ID.
A command exit failure does not prove that no partial mutation committed.
Broker audit envelope 1.1.0 adds caller_agent_id while retaining actor/actor_id
as subsystem labels. request_id uses the originating broker request when present;
event_id stays unique. Historical 1.0 events deserialize with an empty caller
field rather than inventing prior attribution. Policy continues to run in each
isolated caller subprocess, with task-specific checks using the actual claimant.

## Intent Reconciliation RPC

## Acceptance observer capture boundaries

CaptureCoverage is an optional backward-compatible input to the existing decapod.agent-acceptance.v1 capture. Older captures remain readable with capture_coverage.state=unknown. Complete coverage requires the host, kernel, Git and GitHub channels, no dropped events, exact index digests and a retained terminal position. Post-exit independent Git/forge readback is supported. Shared or unknown witness custody is classified incomplete.

<!-- decapod:requirement REQ-INTENT-TRACEABILITY -->
`decapod rpc --op intent.reconcile --params '{}'` returns an advisory,
versioned reconciliation report. It exposes the governed-plan intent digest,
unresolved questions, current code fingerprint and last spec refresh identity,
canonical authored spec hashes, explicit `REQ-*` references, and observable
gaps. It accepts an empty parameter object, requires no session or worktree
for inspection, and does not mutate spec or governance records. Its
`semantic_alignment: not_proven` field is deliberately never a success proof.

## Immutable Intent Change-Impact RPC

<!-- decapod:requirement REQ-INTENT-CHANGE-IMPACT -->
`intent.reconcile` accepts an optional `base_commit` string containing an
exact 40/64-hex Git commit ID. When present, report schema 1.1.0 adds
`change_impact` with immutable base/head identities, sorted changed files
and rename predecessors, authored-material versus generated-only spec deltas,
REQ identifiers explicitly cited in changed authored specs, unmapped
implementation paths, completeness, advisory review/evidence flags and
structured findings. Uncommitted bytes are excluded from this Git comparison.
Invalid symbolic, absent or non-ancestor bases return a validation error.
The original empty-parameter report stays version 1.0.0 without an impact
field. Nothing in this operation authorizes a mutation, approval or completion.

## Bounded local storage inspection

CLI `data database inspect` and RPC `data.database.inspect` expose
`decapod.storage-inventory.v1`. Options bound rows, decoded scan bytes, report
bytes and duration; reads beyond five seconds require an explicit option.
Missing stores remain missing; sampled, unavailable and partial metrics are
labeled. Incomplete inspection has a typed limitation and nonzero exit.
The effective catalog digest covers tables, indexes, triggers and views without
emitting DDL. Checkpoint and prefix metadata samples retain separate coverage.
RPC framing is capped at 32 MiB before JSON decoding. See
`docs/storage-inventory.md` for interpretation and bounds.

## Plan contract revision boundary

`govern plan update`, `phase-add`, `phase-update`, `add-entry-gate`,
`add-exit-gate`, and `update-gate` revoke acceptance and all phase/gate progress
when their proposed contract actually differs. Repeating identical values leaves
acceptance and progress intact. Review the revised contract and explicitly
`govern plan approve`, then satisfy and replay its phases; `enter-phase` and
`exit-phase` return `NEEDS_PLAN_APPROVAL` for draft or annotating plans.

`plan_governance::patch_plan` rejects a combined contract change and accepted
state with `PLAN_CHANGED_REQUIRES_APPROVAL`, preserving the previous document.
Final proposed state, rather than the pre-patch phase list, determines whether
`DONE` is structurally valid. `validate_plan_progress` enforces incomplete-phase
and unsatisfied-completed-gate rejection for execution and publication as well.
The `governed_plan.instruction_readiness` object in inference orientation
reports the current plan's source revision, verdict, source pointers and
remediation. Approval, execution checks and checkpoints, validation, and
publication enforce the same recorded blockers for missing intent, unknowns,
questions, contradictions, and pending spec decisions. The report describes
recorded constraints. Explicit approval records declared authority.
Plan initialization preserves pending spec decisions. Recording or resolving
one of those decisions requires new plan approval.

A plan with selected work records `accepted_selected_work_revision` on approval.
If the accepted policy changes, or the plan predates the revision field,
readiness reports `NEEDS_PLAN_APPROVAL` once current instruction blockers are
resolved. Reapprove the plan and rerun affected proof. Plans without selected
work continue to omit this field.

The public plan CLI regressions live in the existing branch-enforced
`tests/cli_contract_enforcement.rs::plan_governed_execution` module. Their
standalone predecessor was not selected by the source-PR graph. This
executed target makes CLI routing, reapproval, blocker parity, and phase
replay behavior part of the normal required proof without changing its adapter.

## Consumer readiness and repeatable initialization

`proof.required_profile.id = "repo.pr-readiness.v1"` is the supported local consumer
profile. `proof.repository_contract` declares a reviewed command digest,
`source_coverage` rows and per-command `executions`. Every discovered workflow has
exactly one explicit mapping to real required commands; all configured commands
execute. Absolute installed programs, declared runtime/tool files, exact environment,
working directory and timeout are configuration-bound. Each execution entry declares
either single-platform top-level `program` + `toolchain_files` or a mutually
exclusive `platforms` map (`PlatformExecution`) keyed by canonical host platform
(`linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`), preserving
byte-identical `command_contract_digest` values for single-platform declarations
while binding every declared platform alternative into `reviewed_commands_digest`
and `preserve_accepted` (`ACCEPTED_REPOSITORY_CONTRACT_CHANGED`). Unknown IDs,
invalid/unknown/mixed platform declarations, stale pins, empty/optional commands,
silent binary substitutions and missing or duplicate coverage fail closed. Init
exposes both discovered digests for review without updating them or implying proof
success.

A `source_coverage` row may instead declare a reviewed CI-only limitation (#1531):
`{ source = ".github/workflows/ci-only.yml", ci_only = true, reason = "..." }` (`commands`
may be omitted or empty). Such a row pins the limitation through `reviewed_commands_digest`,
requires a nonempty `reason` and no local commands (a `reason` without `ci_only`, or
`ci_only` with mapped commands, fails closed as a false coverage claim), and is reported in
`validation-results.v3` as a `NonApplicable` limitation stage for that workflow —
never counted as a passed or skipped check. When every discovered workflow is
`ci_only`, no row maps commands by design: the required local commands still execute
normally as the repository's local build/test contract and the usual
every-command-mapped invariant does not apply. Rows without the new fields keep their
pre-#1531 serialized identity and digests.

`init` and `init with` share option-provenance-aware preservation: omitted defaults
retain authored configuration even under `--force`; explicit arguments still change
it. The generated GitHub validation workflow fetches complete history and supplies
immutable `CHANGE_EVENT`, `CHANGE_BASE` and `CHANGE_HEAD` to CI-local validation.

## Local CPU companion and model-free startup protocol

`setup laya --runtime <path> --cpu-runtime <path>` registers explicit local native
executable pins. Startup probes and fallback use the existing Laya protocol and
bounded process adapter. A successful probe is not model inference evidence.

## Supplemental Rust worker verification

Generic Rust proof recipes remain physical prerequisites, not model policy.
Configured manifests, features, arguments, dependency locks and timeouts are
bounded and source-bound. Worker outcomes cannot authorize publication, and
this repository declares no required worker recipe.

## Material-spec gate execution records

The validation JSON report's existing `notes` array records material-spec
pass/skip disposition. A valid immutable release emits
`material_specs: outcome=passed proof=version_only_exact_projections`;
a local early exit instead identifies its explicit skipped reason. Required
CI context errors remain failures, never these local skip dispositions.

## Handoff caller and recovery contract

The `todo handoff` interface captures the actual request caller before broker
execution. `--from` asserts the expected recorded owner and `--to` selects the
receiver; neither changes caller identity or trust. The result and task event
preserve actor, source owner, receiver and recovery authority separately.
`plugins::policy::eval_effective_policy` reports the enforced handoff zone,
including verified trust and approval, from the same canonical risk-zone data.

`core::todo::handoff_task_as` supports an explicit in-process request caller and
shares the broker's existing cooperative operator trust semantics for handoff.
It never promotes stored agent trust. Cross-owner recovery additionally requires
an explicit matching source owner and live exact task-bound approval. Successful
recovery consumes the approval records atomically with custody mutation and
records their IDs; failed preconditions retain both state and authority. General,
wrong-target, expired and consumed approvals cannot authorize that recovery.
The reserved local operator identity is not operating-system authentication.

The scoped tests in `tests/plugins/todo.rs` and `tests/plugins/policy.rs` cover
caller/source separation, CLI default caller, operator recovery, policy parity
and rejection boundaries. These tests are authored obligations until full
candidate validation executes; no test or PR-readiness success is asserted here.

The `eval_effective_policy` helper shares `is_read_only_operation` with broker
mutation enforcement and return LOW with no mutation requirements or HITL gate
before reading mutation policy or initializing a datastore. In particular,
`todo.get`, `todo.list`, `todo.status`, and `policy.list` cannot seed TODO state
or inherit mutation-zone trust and approval requirements, including for paths
whose write-risk classification is critical. The read-only side-effect regression
in `tests/plugins/policy.rs` remains authored and unexecuted pending validation.
This helper-level guarantee does not make the entire CLI side-effect-free:
preexisting policy CLI initialization can still initialize policy storage.

The first executed plugin suite on `fe0b7b77` passed policy tests and 24 of
27 TODO tests, but three TODO fixtures failed before exercising their intended
assertions: missing subprocess Git author identity, identical source/recipient
input, and a legacy CLI fixture omitting actual caller identity. The fixtures
now supply explicit caller context and deterministic local test Git identity,
and separately check source-owner and recipient spoof rejection. These repairs
remain unverified until the exact new candidate executes; no runtime policy
requirements were relaxed to accommodate the fixtures.

### Agent/harness execution boundary

Users execute only `decapod init`. All other Decapod interfaces, including
handoff evaluation, approval recording and recovery execution, are invoked by
the AI agent/harness. A human provides intent and explicit approval through
that agent/harness, never a required human operator CLI session. The harness
preserves the actual established caller independently of approval attribution,
expected owner and recipient, and reports the resulting audit. Missing caller
authority remains a blocker; the execution boundary grants no role elevation.

The invoking agent/harness discovers handoff recovery in actual failure output:
`ValidationError` preserves the denial reason and appends `HANDOFF_RECOVERY:`
plus JSON schema `decapod.todo.handoff-recovery.v1`; non-success JSON responses
carry the same object as `recovery`. Fields identify task, actual actor, expected
owner and recipient. `inspect_argv` and `evaluate_argv` provide bounded read and
policy-evaluation actions; `next_action` requires established authority and
conversational human approval when necessary, never self-authorization. It
warns that reconciliation can fail after custody commits, requiring inspection
before retry. Diagnostic construction itself does not read or write state.
Regression assertions cover both early validation errors and JSON precondition
failures without creating storage; these new assertions await exact CI execution.

Other typed failures, including post-transfer reconciliation I/O, emit the same
versioned recovery context to stderr on a best-effort basis before returning the
original typed error unchanged. Failure to write diagnostic output cannot mask
the original error. The context uses a bounded generic reason for these failures
and does not duplicate their potentially sensitive raw cause into recovery JSON;
the ordinary error retains its original cause. Unit regressions cover preserved
I/O classification and diagnostic broken-pipe behavior.

### Integration with request-scoped broker identity

The v0.123.1 accepted broker carries each request's established caller and working
directory into its subprocess. Handoff reads that request identity independently
of expected owner and receiver; merging the broker fix does not promote caller
trust or remove exact recovery approval. Native-proof interfaces and their agent-directed recovery remain intact
alongside this handoff contract.
The earlier fixture-repair candidate `67b166d9` passed both push and PR GitHub
plugin suites; this integrated candidate still requires fresh complete proof.

The concurrent caller regression uses distinct seeded `features` and `docs`
categories while retaining independent caller identities, directories, scopes,
leader traversal and response/persisted-owner assertions. Normal category
validation remains enforced: caller names do not create categories. Buildkite
build 2931 exposed the invalid-category fixture setup before either claim;
the corrected fixture requires fresh official execution evidence.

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

## Regenerated handoff guidance

`docs_cli::todo_handoff_contract` is the canonical generator body for the existing
agent-only caller and ownership recovery contract. `build_docs` emits it between
governance artifacts and explicit claim scopes, preventing Docs Sync from deleting
the tracked handoff section. The focused `trajectory_docs` regression regenerates
command contracts and checks exact inclusion, single emission, required approval
and unchanged trust boundaries. This repair changes documentation generation, not
handoff authorization or task custody. Its runtime regression still requires
execution through the configured validation workflow.

### Native validation recovery diagnostics

Each executed native check may produce `native-N.diagnostic.json` alongside its
private stdout, stderr, and step records in the reported external evidence
directory. The versioned diagnostic identifies the complete check key, elapsed
milliseconds, termination, check-level error and the three related filenames.
This metadata is an agent recovery aid, not an imported receipt or readiness
authority. The independent evidence, candidate and target binding and all
required gates remain necessary; incomplete or failed execution cannot publish a
successful completion bundle.

## Concurrency and recoverable evaluation

Task claims expose advisory source overlaps and `custody_pending` authoring
state. `workspace ensure` verifies a claimed task's observed checkout before
admitting authoring. Secondary ownership has an explicit independent-task
recovery diagnostic, rather than borrowing the primary lease. `resource:<name>`
is an explicit local mutable-resource reservation; the cloud task/event profile
returns `RESOURCE_CUSTODY_PROFILE_UNSUPPORTED` for that capability.

Cross-owner handoff approvals bind task, current owner, lease generation and
receiver, expire within the supported 24-hour window and are consumed only by
successful transfer. Failed diagnostics supply current generation and the exact
policy evaluation target without fabricating approval. The policy CLI's
approving `--actor` is separate from its executing caller.

Prompt evaluation returns `invalid_input` or `error` with `evaluated=false` for
unevaluated requests and nonzero exit. Recovery requests complete-original-prompt
evaluation without human approval for invocation correction. `allow` and `block`
retain their policy meaning and exit semantics. Compatibility `/query` / `/batch`
transport remains unchanged; native RPC/hosted proof is not inferred from it.

## Checkpoint history inspection and recovery

`govern artifacts verify-checkpoints --format json` returns the versioned
`decapod.checkpoint-history.v1` assessment. `scope=checkpoint_history` and
`publication_ready=false` prevent confusing this gate with complete readiness.
`history_proven`, `inspection_complete`, exact base/head commits, verified
commits and per-commit findings expose proven, unproven-history, invalid-history
and unavailable outcomes. Each finding names its commit, tree, obligation,
recovery and material digest when knowable. An incomplete assessment is explicit.

`govern artifacts record-history-recovery --source-ref <ref> --reason <text>`
requires a fresh admitted workstream at its accepted base. It records current
actor/custody, immutable source identities and gap assessment, with
`historical_proof=not_proven` and `exception_authorized=false`. It neither copies
source nor changes its ownership/history. Identical calls are idempotent;
conflicting context is rejected. `resolve-obligation` requires the recovery
observation to be archived in Git before retiring its active obligation.
Publication still independently verifies every commit in the new range.

## Event storage compatibility

Event physical layout revision 2 adds no CLI/RPC fields and changes no proof
encoding. Historical DDL remains available to migration fixtures; current
initialization no longer creates `idx_events_stream_seq`. The full unique
`idx_events_stream_seq_unique` continues enforcing stream-local order identity.
`EVENT_INDEX_COMPACTION_UNSAFE` identifies altered prerequisite definitions.
Older stores missing the unique tree receive it additively; duplicate sequences
fail with the original typed storage error and rollback, without normalization.
Native PostgreSQL uses Propodus's own migrations; the SQLite index migration is
never sent through cloud RPC.

## Laya-only optional setup and initialization

`setup laya` supports cache-directory, runtime, CPU companion, offline and
update-check options. `init --laya-decisions[=true|false]` explicitly selects the
optional assessment policy; omission preserves it. Init preserves current Laya
settings and opaque user extension tables. Only `[laya]` has model-policy
semantics. No retired model configuration or receipt type is an API alias.

## Relational compaction compatibility

The `sqlite.compact_redundant_relational_indexes.v001` forward migration
changes only redundant local SQLite btree structures. No CLI/RPC, Dactyl
operation, task revision, event sequence, transaction semantics, or cloud
schema change. An unexpected historical index or missing unique enforcement
raises `RELATIONAL_INDEX_COMPACTION_UNSAFE` and rolls back all index removal.
Freed SQLite pages are reusable but are not auto-vacuumed.

## Human setup and cloud handoff presentation

Interactive `decapod init` presents Project, Preferences and Review with
Recommended/Customize and Apply/Edit/Cancel choices. Arrow keys, typed choices,
Enter and Escape work in supported terminals; redirected output and `--proof`
retain unattended behavior. Preview writes nothing; cancellation before apply
does not create a new directory or initiate cloud authentication. Reinitialization
preserves existing backend, isolation and structured proof settings.
An inherited terminal supports the same keys when `/dev/tty` is unavailable.

The cloud review describes account sign-in and service-confirmed repository
access. It accepts no seat roster, provider credential or local price declaration.
After apply, the accepted managed-session flow may return `onboarding_pending`,
`action_required` or a denial; these remain non-success and cannot produce the
terminal ready receipt. Existing headless continuation, private custody, explicit
restart and server-readiness contracts are preserved. No managed-project selector
or protected hosted-payment assurance is added here.

## Validation proof lifecycle

Validation evidence rules execute at the terminal publication boundary. `validation_proof` identifies the actual current invocation's complete-suite proof, not the legacy prerequisite receipt in `governance.json#/sections/validation`. That legacy receipt keeps its direct `receipt_hash` shape and integrity check. Workunit completion applies only to a current task with an explicit durable workunit declaration; journal lookup failures and missing, invalid or stale declared projections block instead of becoming an absent contract.

Only the kernel optional workunit-completion rule can become inapplicable when the authoritative journal reports no declaration. A separate mandatory project or task rule still evaluates and fails when required workunit evidence is absent. Optional manifest epoch fields constrain evidence when provided; the supported current execution binding positively binds the actual epoch when those legacy fields are unset.

Task binding on a managed `agent/<actor>/<topic>` branch reads task identifiers from the topic. A task-shaped actor name does not declare another task. Legacy unnamespaced and `agent/<task>` branches and multiple task identifiers in a topic retain their existing matching and mismatch checks.

## Explicit managed project routing

`cloud projects` and `cloud project use|create` consume the existing version-one account status/register channel. A saved numbered choice references the exact prior directory for its managed account. Creation persists an immutable UUID/name before the request and retains the response reference after success; ambiguous outcomes reconcile the same UUID. Selected project status must echo its project and managed account before use. Text output shows names/status; credentials and routing records remain outside repository configuration.

`tests/supabase_service.rs` declares the separate `local-native-projects-v1` consumer profile. An independent fixture owner supplies two ordinary managed bearers, disposable loopback PostgREST, and private client/receipt paths. The first phase selects a real account project and observes a shared native task through two CLI processes; the second phase requires the owner to revoke one account before checking its next operation. Missing provisioned services are unavailable. Modeled session issuance, HTTP fixtures, real local PostgreSQL, hosted authentication and released artifacts remain distinct proof categories.

The resolved native project also supplies the repository field of newly created tasks. Before the first possible write dispatch, the existing machine-private todo operation journal atomically binds the operation to a digest of its resolved service/project route. Preflight login and initial project selection retain the same operation ID; subsequent selection changes cannot replay an uncertain or successful write into another project. Older unknown records remain bound to their original canonical repository semantics. The real PostgreSQL consumer exposed the former Git-label write mismatch; that failed candidate supplies no successful native proof.

## Versioned cloud mutation receipts

Cloud todo receipt cache v2 is an object with version=2 and records. The reader accepts legacy flat record arrays, preserves their uncertainty and original repository semantics, and rewrites them as v2 under the stable lock. Unsupported future versions fail without replacement. Server request/result contracts and the cloud-session credential record remain unchanged.

## PR 1666: accepted v0.143.2 source integration

The existing public provider and Budget interfaces retain HTTP403/429 failures and cancellation/deadline semantics. Missing or malformed quota reset information cannot authorize another request or a ready judgment. No alternate credential, provider, receipt or daemon is introduced.

## PR1666 current-master integration

Existing snapshot-provider calls and typed failures remain unchanged. HTTP403/429 denial remains immediate and no authentication fallback is added. Integration preserves the current source-CI event contract and its exact base/head binding.

## PR1663 integrated storage behavior

Preserve versioned journal/transfer and inventory outputs, checked write admission and explicit-only page reclamation. Existing custody and resource APIs remain exported. No provider/check requirement is removed; current-source inventory is reviewed after accepted-master integration.

## PR 1662: accepted v0.143.2 source integration

Existing `data database` maintenance/capability/lock/audit CLI and RPC operations report allowed, denied or unsupported capability decisions. Candidate-only opt-in remains `DB_MAINTENANCE_POLICY_UNACCEPTED`; owner repair is separate. Configured local authority cannot imply authenticated cloud access.

## PR1662 current-master preparation

Preserve symmetric data.database CLI/RPC capability discovery, diagnostics, bounded maintenance and audit interfaces. Policy admission must happen before startup migrations for maintenance commands; raw SQL, destructive replacement and arbitrary destinations remain outside the delegated contract.

## Bounded independent collection (#1573)

Public403 failures retain operation/method/endpoint/status and bounded numeric
reset hints, without treating an authenticated diagnostic client's quota as the
public reader's grant. A safely replayable collection starts only after the
reported window and actual workflow production/completion, with source/target
rechecked. Unknown, missing and unsupported proof cannot become readiness.

## Maintenance proof scope (#1568)

The supported `data database` / `data db maintain` CLI and `data.database.*` RPC
contracts are unchanged. Required cases exercise default denial, canonical local
opt-in, worktree self-elevation rejection, policy revocation, scoped capabilities,
backup restrictions, unsupported destructive operations and concurrent retry.
Two deterministic workers exercise actual claims/workspaces and custody; this is
not a demonstration of two native LLM agent integrations. Existing operator
recovery fixtures remain diagnostic and do not grant agent recovery authority.

## SDK resource and uncertainty compatibility (#1667)

The shipped 0.15/0.16 API adds `ResourceBudget`, `open_with_budget`, `visit_rows`,
`has_table`, `has_column`, failure-origin/mutation-outcome classifiers and logical
connector/session types without replacing the existing open/read/write facade.
The 0.16.1 patch retains identical Rust library bytes. This dependency adoption
does not claim that every caller has migrated to the additive interfaces or that
a remote capability error grants local fallback or replay permission. Existing
backend owners remain authoritative for those decisions.

### Local SDK value and parameter ceilings

The physical local bridge retains an 8 MiB per-value compatibility ceiling and
allows 16 MiB per bound parameter set so a ceiling-sized value can coexist with
its primary key and metadata. These are separate resource limits. SDK v1 charges
BLOB result bytes at 32 times their raw length, so the local decoded-result
accounting ceiling is 272 MiB: one 8 MiB component plus 16 MiB of accounted
headroom. This is an accounting bound, not a buffer allocation or a new logical
field allowance. Row counts and cloud budgets retain SDK defaults; application
field admission remains unchanged. The real SQLite regression tests the exact 8 MiB boundary with a
bound key, lossless re-read, unrelated update and rejection before a write of
a value exceeding the cell ceiling. A codec decoding guard does not authorize
larger application records.

The journal regression persists and independently reconstructs a retained
codec-0 component at the full cell ceiling, checking its exact byte length and
SHA-256 through the production component owner. It does not rewrite historical
bytes or establish task completion. New text values above the cell ceiling and
aggregate parameter sets above their separate budget still fail before mutation.

## Full claims with diagnostic gate overrides (#1659)

`READINESS_GATE_OVERRIDE_UNSUPPORTED` identifies an active Git/tooling skip or a
truthy fingerprint skip. Remove the override and obtain fresh validation in the
claimed worktree. Presence-only Git/tooling flags remain active even with empty,
zero or false strings; the existing fingerprint truth-value parser is preserved.
Explicit `ci_local` and `project_prerequisites` diagnostics retain their output
scopes and cannot yield `publication_ready=true`. An audited validation bypass
also remains non-proof. No new command, adapter policy or verdict taxonomy is
introduced. Older brokers reject unfamiliar context fields; inspect uncertain
operation outcomes rather than blindly replaying a write.

## Accepted repository-local contract changes (#1658)

The existing validation runtime returns the actionable
`ACCEPTED_REPOSITORY_CONTRACT_CHANGED` blocker when a candidate removes or replaces
accepted local obligations, even with internally consistent new review digests.
The check precedes execution-provider selection. Remove the weakening and retain
the accepted checks, or first establish a separately accepted policy transition
on the target. Additional required checks are allowed. Initial local adoption and
unchanged accepted contracts continue through the existing runtime and receipt
interfaces; no new command or bypass is exposed.

### Source-definition changes

`ACCEPTED_REPOSITORY_CONTRACT_CHANGED` also identifies replacement of the accepted
local source-definition digest. Recomputing a candidate digest cannot authorize
changed inventoried check scripts, build/dependency definitions or provider
inputs. Retain the accepted inventory or establish the reviewed revision on the
target before revalidation. Additive commands under that inventory and first
local adoption remain supported; no override or second policy store is added.

## Group broker workload budget

`src/decapod/core/group_broker.rs` accepts the optional
`DECAPOD_GROUP_BROKER_REQUEST_BUDGET_MS` workload input on the Unix broker path.
The default is 120000 milliseconds; valid explicit values are 1 through 300000.
Malformed, zero and oversized client values fail before mutation admission.
Native peers also face the hard maximum before a new dedupe receipt can be created.
A matching durable outcome is resolved first: expired or overlong retry deadlines
cannot replace an existing UNKNOWN or committed result with NOT_COMMITTED. The
real execution-boundary regression checks both outcomes and both retry timings,
including the unchanged stored result and commit marker. No new operation runs
when the same-ID outcome is already recorded.
An explicit policy or delegated-grant refusal before a local `todo archive` or
`todo done` transaction returns `NOT_COMMITTED` with `BROKER_POLICY_DENIED`,
the typed policy or `GRANT_CUSTODY_NOT_HELD` diagnostic (including the supported
completion path for scoped/delegated tasks), and no commit marker or retry
delay. A same-ID request returns the stored denial without re-executing the
child worker. The foreground acceptance window follows the originating request
budget, and existing per-command limits and UNKNOWN/replay handling remain in
force.

`tests/group_broker.rs` declares its existing 300-second twenty-client workload
at both the outer process boundary and broker request boundary, retains the
all-twenty exact-once assertions, and exercises invalid inputs through the actual
CLI with no task or receipt mutation. The native oversized-deadline regression
traverses the real execution boundary. Fresh hosted verification is required;
these declarations are not a successful validation observation.

## Canonical workunit validation contract (#1660)

Existing workunit CLI operations remain the request surface, extended with
`decapod govern workunit converge [--task-id <id>] [--dry-run]` and typed
`proof_status` (`proven` | `not_proven` | `stale` | `absent`), `split_store`,
`atomic_domain_supported`, `audit_records`, and `convergence_hint` fields on
`WorkUnitJournalStatus` (and `proof_status`/`split_store`/`atomic_domain_supported`
on `govern workunit status`). `record-proof` records a declaration; requesting
VERIFIED requires a current canonical full observation for exactly one supported
`validate_passes`/`validated_commit` obligation. The kernel derives the result,
epoch and optional validation-record selector. Caller-supplied selectors cannot
import producer success. File artifact paths retain byte-integrity semantics.
Separately initialized workspace-local datastores return
`WORKUNIT_PROOF_ATOMIC_DOMAIN_UNSUPPORTED`; explicit `converge` archives
workspace-local records into `.decapod/data/split-store-audit/` as `not_proven`
audit history without promoting split records to `VERIFIED`, restoring atomic
canonical-store execution for fresh validation. Historical JSON omits the
optional field; Rust manifest literals add `validation_record: None`, and
verification consumers pass repository context to
`validate_verified_manifest(root, manifest)`. Publication and human merge
authorization remain independent operations.

## Scoped container-runtime recovery during prerequisites

`src/decapod/plugins/container.rs::heal_container_runtime_override` first uses
the existing disabled-runtime marker predicate. A missing or unrelated override
returns unchanged without probing or starting a container engine. An existing
disabled-runtime override retains the existing availability probe and scoped
recovery behavior. Required validation checks and publication proof requirements
remain independent of this optional preparation step.

The isolated subprocess regression in `tests/unit/plugins/container_tests.rs`
observes runtime invocations for missing, unrelated and disabled override cases,
and checks preservation of unrelated content. It does not claim live container
isolation or publication readiness. The actual CLI runtime probe retains its
10-second per-call and 20-second aggregate requirements; fresh hosted execution
must establish the resulting candidate's behavior and timing.

## Legacy input recovery scope (#1657)

Normal supported startup/workspace/task interfaces reuse the existing migration
owner's inert-placeholder handling. There is no new slash command or agent
prompt requirement. TASK_JOURNAL_MIGRATION_REQUIRED continues to block non-inert
TODO inputs beside canonical journal state. Explicit V1 recovery below covers
only empty input or exact canonical copies; general historical reconciliation
remains required. See
`docs/architecture/legacy-todo-recovery.md`.

## Versioned legacy retirement interface (#1657)

`decapod todo journal reconcile-legacy` reviews the canonical main repository's
local store before normal migration/session-presence writes. JSON distinguishes
empty/canonical_copy/unmatched/corrupt/unverifiable inputs and returns a review
SHA only for supported inputs under an explicit `todo.legacy.reconcile` grant.
`--expected-review sha256:<digest>` requires an active local session password
and rechecks exact identities, bytes and canonical policy. `--prepare-only`
requires that review token, persists intent and preserves the source for
interruption/recovery. The same apply request resumes a prepared operation.
No arbitrary source path, destination or SQL input is accepted.

`governance.rbac.legacy_todo_reconcile_roles` defaults to empty; neither journal
repair nor ordinary maintenance grants this permission. The receipt records
physical archival only: every response leaves `publication_ready=false` and
`completion_proven=false`. A committed retry reports a historical outcome,
without asserting current canonical validation; a reappeared legacy source
blocks reuse. Unsupported nonmatching historical stores stay blocked. See
`docs/architecture/legacy-todo-recovery.md` for the exact scope and recovery
limits; this is not completion of all #1657 migration requirements.

## Nix release gate outputs (#1626)

`Select Cachix publisher` retains `publish=true|false`; packaging retains
`run=true|false`. Both recognize ordinary two-parent release merges and
one-parent release commits such as `chore: release v0.138.0 (#1624)`. Parent
shape must be supported and the selected subject must retain the existing
`chore: release v` prefix. The credential-free owner fetches the exact protected
pushed SHA at depth two, sufficient for the selected commit/parent subject.

Manual `workflow_dispatch` still requests packaging proof only. The native-owner
conditions and publisher dependency/ref/event restrictions remain unchanged;
manual or imported/self-hosted execution cannot grant Cachix publication.

## Canonical local Git proof (#1069)

An accepted `proof.repository_contract.canonical_local_target = true` uses ordinary CLI/RPC validation against the canonical local branch. `readiness.ready` refers to that exact local subject with `scope=repository_local_git_readiness`; `publication_ready` stays false. `qa verify commit` inspects canonical historical proof. `workspace publish` and the independent final PR gate reject local-only target authority before remote publication. Omitted/false mode retains existing digests and GitHub behavior. Candidate-only mode, changed branch, strict profile and cloud selection cannot activate the local host.

## Merged governance journal reconciliation (#1780)

`decapod govern artifacts reconcile-merge` provides a supported recovery path
when a Git 3-way merge (`MERGE_HEAD` present, e.g. `git merge --no-commit -X
ours`) leaves `.decapod/governance.json` conflicted or failing with
`Trajectory artifact hash mismatch`. The command requires an active merge
(`GOVERNANCE_MERGE_NOT_IN_PROGRESS` otherwise), reads only immutable Git commit
objects (`HEAD`, `MERGE_HEAD`, and `merge-base --all`) rather than trusting
corrupted working-tree bytes, and fails closed on conflicting unaccepted PR
authority (`GOVERNANCE_MERGE_AUTHORITY_CONFLICT`), ambiguous merge bases
(`GOVERNANCE_MERGE_AMBIGUOUS_BASE`), or contradictory check proof statuses
(`GOVERNANCE_MERGE_PROOF_CONFLICT`).

Same-workstream merges reconcile additive `trajectory` sets, merge `claims`,
`resolutions`, `checkpoints`, `plan`, and `custody` state (re-sequencing
divergent custody events/steps and remapping `loop.custody_event_id`), clear any
stale `validation` receipt when trajectory or validation changed, and recompute
`proof_status`, `verdicts`, and `artifact_hash` via `with_recomputed_hash()` so
failed or missing proof never becomes passing. For a shared intent, the
reconciler preserves the original request, its source provenance, and the
common instruction history. It retains a one-sided append and rejects
conflicting revisions or a truncated history. Accepted-target merges
(`origin/<target_base>`) retain the complete active workstream journal while
carrying forward newly accepted baseline policy and unresolved obligations.
`tests/merged_governance_journal_1780.rs` exercises the real binary across
`git merge --no-commit -X ours` recovery, checkpointed merge commit
verification (`verify-checkpoints --publication-material`), and negative proof
and authority controls.

## Todo-scoped /tmp cleanup guidance (#1798)

`src/decapod/core/validate.rs` exposes `resolve_validation_task_id`, `validation_temp_root`, `todo_tmp_cleanup_instruction_for_task`, and `todo_tmp_cleanup_instruction`, resolving the active todo scope (`DECAPOD_TASK_ID` or branch-encoded task ID) to `<temp_dir>/decapod_validate/<task-id>` without modifying internal `create_validation_temp_path` or `cleanup_validation_temp_paths` ownership semantics.

When validation succeeds (`ValidationGuidance::for_outcome(true)`, `ValidationGuidance::for_readiness_outcome(true, Mode::Required, Decision::Accept)`, `decapod validate`, and `validate.run` remote readiness payloads) and when PR creation completes (`workspace::publish_workspace_with_readiness` warnings via `workspace::pr_admission_warnings` and `decapod qa diagnose` `cleanup_guidance` when `next_command == "decapod workspace publish"`), Decapod instructs the agent to flush ONLY that todo's `/tmp` build and scratch directories (such as `<temp_dir>/decapod_validate/<task-id>` and any todo-scoped `CARGO_TARGET_DIR` under `/tmp`). The instruction explicitly forbids wildcard or root-level deletion of `/tmp`, deleting another concurrent agent's or sibling todo's `/tmp` path, and touching shared `/tmp/decapod` controller sockets/state or active sibling directories. The existing `PublishResult`, `WorkspacePublishResult`, and `ValidationGuidance` wire shapes remain unchanged. `docs/agent/command-contracts.md` (`docs_cli::readiness_contract` and the `decapod workspace` contract) and `docs/agent/state-model.md` document the same todo-scoped `/tmp` cleanup rule, verified by `tests/tmp_build_cleanup_guidance_1798.rs` and `tests/unit/plugins/verify_tests.rs`.

## Read-only budgeted projection and retention contract (#1734)

- **Schema & Authority Boundary (`decapod.projection-budget.v1`):** `core/projection_budget.rs` (re-exported through `core/projection.rs`) defines strictly read-only, non-authoritative projection envelopes (`EventProjectionPage`, `WorktreeProjectionPage`) carrying `read_only = true`, `authoritative = false`, `status` (`complete` | `partial_has_more` | `degraded`), `degraded_reasons`, `metrics`, `budget`, and deterministic SHA-256 receipts (`content_sha256`, `window_receipt_sha256`, `continuity_receipt_sha256`, `receipt_sha256`). Independent observability clients (such as Darkmatter) consume these contracts without embedding visualization state machines or UI dependencies into Decapod.
- **Event Cursor & Retention Interface:** `EventProjectionQuery { stream, after_seq, subject_kind, subject_id, event_type, budget }` executes via `project_events_read_only` (using `core/db.rs::db_connect_readonly_bounded`) or `project_events_on_conn`. `EventProjectionCursor` exposes `after_seq`, `next_seq`, `last_event_id`, `retention_floor_seq`, `retention_anchor_sha256`, `disposition` (`continuous` | `starts_at_retention_floor` | `behind_retention_floor`), and `has_more`. `apply_bounded_event_retention` and `read_retention_anchor` manage `decapod.event-retention-anchor.v1` watermarks in `meta(namespace='event_retention')`.
- **Worktree Inventory Interface:** `WorktreeProjectionQuery { after_worktree_path, include_dirty_summary, budget }` executes via `project_worktrees_read_only` using `GIT_OPTIONAL_LOCKS=0`, returning deterministically sorted `WorktreeProjectionEntry` items with bounded `dirty_file_count`, `dirty_truncated`, `sample_dirty_paths`, and `next_cursor` pagination.

## Risk-map warning CLI contract (#1782)

`src/decapod/cli.rs` mounts `PolicyCli` (`src/decapod/plugins/policy.rs`) exclusively under `Command::Govern(GovernCommand::Policy)`, exposing risk-map initialization and verification at `decapod govern policy riskmap init` and `decapod govern policy riskmap verify`. Both missing-map diagnostics—`src/decapod/core/validate.rs::validate_risk_map` and `RiskmapSubcommand::Verify` in `src/decapod/plugins/policy.rs`—derive their warning guidance from `plugins::policy::missing_riskmap_warning` and `plugins::policy::RISKMAP_INIT_COMMAND` (`decapod govern policy riskmap init`), removing the previously emitted unsupported `decapod riskmap init` and `decapod policy riskmap init` paths. Read-only `RiskmapSubcommand::Verify` remains unauthenticated by `policy.control`, while `RiskmapSubcommand::Init` retains its existing `enforce_broker_mutation_policy(..., "policy.control")` (`core` trust) gate.

Scoped regression coverage in `tests/unit/core/validate_tests.rs::risk_map_warning_recommends_supported_cli_command_and_clears_when_present`, `tests/plugins/policy.rs::riskmap_verify_recommends_supported_cli_command_when_missing`, and `tests/cli_contract_enforcement.rs::documented_bootstrap::risk_map_warnings_recommend_supported_cli_command_paths` checks `Cli::try_parse_from` and real CLI binary execution across missing-map warning emission, `--help` resolution, unsupported-path rejection, `core`-trust enforcement, and warning clearance once `RISKMAP.json` exists; complete exact-candidate validation remains required before PR publication.

## Compact storage v2 compatibility floor (#1739)

`core::schemas::STORAGE_MIN_READER_VERSION` and `core::schemas::STORAGE_MIN_WRITER_VERSION` are `"0.144.2"`, and `core::migration::all_migrations()` sets `min_version = "0.144.2"` and `target_version = "0.144.2"` on `sqlite.compact_lossless_storage.v002` (`sequence: 1200`), matching the first release that implements `_ce_v1` envelope reconstruction (`core::events::reconstruct_stored_payload`) and component-backed journals. `core::events::{query,query_all_on_conn,query_subject_on_conn,query_subject_event_on_conn}` enforce `check_read_compatibility`, and `core::events::{ensure_tables,append_on_conn,check_subject_append_capacity}` enforce `check_storage_format_compatibility` (`STORAGE_FORMAT_INCOMPATIBLE`). Existing v2 datastores stamped `0.141.0` prior to #1739 are restamped to `0.144.2` on `activate`/migration and write-side table initialization (`reconcile_v2_storage_format_metadata`) without mutating event/task rows, downgrading higher valid floors, touching unmigrated v1 stores, or writing on read-only connections.

## Verifiable broker writer incarnation and orphan recovery (#1783)

`BrokerEvent` in `src/decapod/core/broker.rs` extends new `pending` audit events with backward-compatible optional fields `writer_pid`, `writer_start_id`, `writer_boot_id`, `writer_host_id`, and `writer_pid_ns` populated by `WriterIncarnation::current()`, while terminal and acknowledgment events omit them when unset. `DbBroker::verify_replay` and `decapod data broker verify` populate each `Divergence` with `writer_liveness` (`active` | `stopped` | `unknown`), `human_review_required`, `liveness_detail`, and any captured `writer_*` provenance fields.

`BrokerCommand::Repair` (`src/decapod/cli.rs`, routed to `DbBroker::repair_with_options` in `src/decapod/lib.rs`) adds `--acknowledge-unknown-writer` and reports `writer_liveness`, `human_review_required`, `liveness_detail`, `acknowledgment_required`, and `acknowledged_unknown_writer` in `RepairReport`. Active writers (`writer_liveness = "active"`) are unconditionally refused in both preview and `--apply`. Proven stopped writers (`writer_liveness = "stopped"`) repair directly with `--apply` without waiting on age thresholds or requiring overrides. Legacy provenance-free, partial, cross-host, or unverifiable pending events report `writer_liveness = "unknown"` and `human_review_required = true` in `verify` and `repair` preview, and refuse silent `--apply` unless `--acknowledge-unknown-writer` is explicitly provided after human review. See `docs/agent/error-recovery.md` and `docs/agent/command-contracts.md`.

## Explicit actor identity on claim and workspace boundaries (#1737)

`todo::claim_task_with_lease` (covering CLI `decapod todo claim`, cloud
`TodoCommand::Claim`, `todo renew`, `todo yield`, `todo heartbeat --autoclaim`,
`todo worker-run`, `todo add-owner`, and explicit `--owner` on `todo add` /
`todo edit`), `workspace::ensure_workspace` (CLI `decapod workspace ensure`
and RPC `workspace.ensure`), and `core::mentor::reflection::custody` reject
missing, whitespace-only, or `"unknown"` actors via
`core::authoring::is_missing_or_unknown_actor` before mutating task custody or
creating a branch/worktree, failing closed with `AUTHORING_ACTOR_REQUIRED` and
explicit `DECAPOD_AGENT_ID=<actor>` guidance.

Read-only inspection and intake surfaces (`todo list`, `todo get`, `todo show`,
`workspace status`, `docs ingest`, `eval`) and ownerless `todo add` remain
usable when `DECAPOD_AGENT_ID` is unset. For pre-existing tasks whose
`assigned_to` is `"unknown"`, an explicit non-`"unknown"` actor can adopt the
task via exclusive `todo claim` or `workspace ensure --branch` when
`authoring_bindings` holds no real-actor checkout custody and `task_owners` holds
no other real primary owner; adoption emits `task.release` with reason
`unknown_actor_adopted` and advances `lease_generation` (`lease_lifecycle = "reclaimed"`).

## Acceptance observation export (#1757)
`decapod trace flight-recorder acceptance --capture <private-index>` reads
`decapod.agent-acceptance.v1` capture data and prints a redacted, versioned event
manifest. It reports observed autonomous admission, historical PR identity,
current applicability, interventions, source classes and unresolved findings.
Both publication_ready and merge_authorized are always false. Captured original
objective identity, executable/repository binding and evidence hashes are
mandatory; agent declarations cannot stand in for tool/kernel observations.
Consumers must preserve private-capture and cooperative-host assurance limits.

## Audit evidence and invocation scope (#1069)

The refreshed implementation map changes no CLI/RPC interface. Existing native
context, scope/admission, observed state, validation and publication surfaces
remain the integration contract. A runtime must invoke them; instruction files
and hooks cannot intercept arbitrary conversation or shell mutation.

The map distinguishes actual CLI prerequisite admission from complete runtime
proof in a fixture transport, source-CI execution from a full native receipt,
physical recovery from task completion and publication eligibility from merge
authority. It preserves the pending native reference integration and independent
service/forge enforcement boundaries. Source-bound diagnostic links do not waive
any required command, provider, custody or current-target requirement.

## Accepted v0.146.0 audit reconciliation

This map now uses accepted master `e9c40e929ee33aa5443c38b57276f96111db0b92` and the installed 0.146.0 kernel. The accepted #1699 bounded escalation CLI/RPC reference is implemented and covered by its exact-source execution; it is not complete external runtime adoption, semantic reasoning proof or the ten-worker A–H demonstration. Prior baseline paragraphs remain historical audit context. Pending #1697 physical recovery and #1702 canonical local-target admission are kept separate from accepted enforcement until individually verified and merged. Source-CI diagnostics do not substitute for the unchanged full native provider contract.

## Accepted repository-local contract changes (#1658, #1738)

The existing validation runtime returns the actionable
`ACCEPTED_REPOSITORY_CONTRACT_CHANGED` blocker when a candidate removes or replaces
accepted local obligations or updates `reviewed_sources_digest`, even with
internally consistent new review digests. The check precedes execution-provider
selection. When a legitimate transition is required, `verify_accepted_transition`
in `src/decapod/core/repository_profile.rs` computes the deterministic
64-hex-character `repo_policy_transition_id` bound to
`(accepted_base_sha, candidate_head_sha, accepted_sources_digest,
candidate_sources_digest, accepted_commands_digest, candidate_commands_digest)`
under scope `"repo.pr-readiness.v1"` (`POLICY_TRANSITION_SCOPE`), and checks the
canonical main `.decapod/data` policy ledger (`policy::policy_db_path`,
checked read-only via `has_live_scoped_approval_on_conn`) for an active,
bounded-lifetime, non-revoked approval granted via `PolicyCommand::Approve`
(`"policy.control"`).

When no matching active approval exists, `ACCEPTED_REPOSITORY_CONTRACT_CHANGED`
includes the old-to-new digests and the exact
`decapod govern policy approve --id <transition-id> --scope repo.pr-readiness.v1`
command. Once approved by a `policy.control`-authorized maintainer,
`validation_runtime` and `workspace::canonical_local_readiness_repository`
admit the reviewed `repo.pr-readiness.v1` contract into the standard
`required_catalog` and execution pipeline so all transitioned required checks
run against the exact candidate before `workspace publish`. Additional required
checks under an unchanged source inventory and initial local adoption continue
without transition approval; `REQUIRED_PROFILE_DOWNGRADE` from
`decapod.pr-readiness.v1` remains unconditionally blocked.

### Source-definition changes

`ACCEPTED_REPOSITORY_CONTRACT_CHANGED` also identifies unapproved replacement of
the accepted local source-definition digest. Recomputing a candidate digest
cannot self-authorize changed inventoried check scripts, build/dependency
definitions, or provider inputs. Retain the accepted inventory or obtain a
`policy.control` transition approval bound to the exact base, head, and source/command
digests before revalidation; no override or second policy store is added.

## Target-scoped repository proof (#1740)

- `ValidateCli` (`src/decapod/cli.rs`) accepts `--target <TARGET>` and `ValidateRunParams` (`src/decapod/core/rpc.rs`) accepts optional `target: Option<String>` for `repo.pr-readiness.v1` (`validation_buildkite_preflights = false`). `--target` is rejected for `govern project-check`, `--bypass-validation`, Buildkite snapshot handoff flags, and `decapod.pr-readiness.v1` (`TARGET_SCOPE_UNSUPPORTED` / `READINESS_INVOCATION_INVALID` / `PROJECT_CHECK_SCOPE`).
- `RepositoryContract.targets` (`BTreeMap<String, DeploymentTargetContract>` in `src/decapod/core/repository_profile.rs`) declares reviewed `commands`, `depends_on`, `shared_inputs`, and optional `platforms` (`CANONICAL_PLATFORM_KEYS`). Empty `targets` preserves pre-#1740 `command_contract_digest` values byte-for-byte; non-empty `targets` is included in `command_contract_digest`.
- `ValidationReport` (`src/decapod/core/validation_runtime.rs`) exposes `target: Option<String>` and `resolved_targets: Vec<String>`, emits `scope = "repository_target_readiness"` (or `"repository_local_git_target_readiness"`), and forces `publication_ready() == false` whenever target-scoped. `completion/native-readiness-receipt.json` binds `"scope"`, `"target"`, `"resolved_targets"`, and `material.head_revision` inside `"receipt_hash"`.

## Workspace diagnosis (#1071)

`decapod workspace diagnose --json` returns
`decapod.workspace-diagnostic.v1` and a deterministic exit status.
`--operation workspace.authoring` selects a local eligibility check.
`--offline` reports remote dimensions unavailable without contacting the
forge. The default publication diagnosis lists blockers and sends agents
to the live publisher for exact validation and readback.

## GitHub Actions preflight timing record (#1400)

A remote GitHub Actions validation reports elapsed stage times on standard
error. After the initial terminal recheck it can retain
`github-stage-timing.json` under the reported evidence path with
`provider_terminal_wait_ms`, `custody_collection_ms`, `terminal_recheck_ms`,
the candidate and accepted base revisions, and `measurement_only: true`.
The wait can include provider queueing, execution, and polling. The record
does not authorize publication.

## Independent review reporting (#2054)

`workspace diagnose --pr <N> --json` can expose
`target_pr.review_observation` for a current, matching open PR. Its
`review_required` status produces the `INDEPENDENT_PR_REVIEW_REQUIRED`
blocker after the required checks pass. For the same observed PR,
`target_pr.ref_update_observation` reports `restricted`,
`no_update_rule_observed`, or `unavailable`, with applicable ruleset IDs.
The branch-rule observation can run while checks are pending. Offline or stale
observations remain unavailable. An observed rule produces
`PROTECTED_REF_UPDATE_RESTRICTION_OBSERVED`. The publisher and forge continue
to check live authority.

## Workspace prune reports (#2034)

`decapod workspace prune` and validation's cleanup step reuse the same
worktree inventory. Prune reports still carry the stable workspace path and
reason for each removal or skipped candidate. The current process workspace
and unknown directories are preserved, and registered branches with
unpublished commits are ineligible based on the existing ancestry check.

## Readiness and evidence scope

Cold state readers expose instruction identity and revision. Preparation, approval, execution checkpointing, validation and publication apply the same recorded blocker and remediation. An actual native-call observation binds its terminal result to the current candidate, accepted base and policy, instructions, task custody and measured producer. Retained denial evidence remains available after a legitimate repair. Publication verifies final head and live target independently. Hosted or unobserved effects retain unresolved coverage.

## Exact release projection interpretation

A source-development manifest binds the immutable entrypoint bytes in
`content_hash` and the renderer at `decapod_release` in `template_hash`
and `fingerprint`. The release verifier recomputes both bindings and checks
the refreshed entrypoint bytes against the classified release head.

The release projection checker remains read-only and returns a failure for any unexpected projection. Under verified source-development policy, entrypoint versions may differ from the package or spec-manifest release while their committed bytes and fingerprints remain canonical. Even another well-formed, correctly fingerprinted header is rejected if it differs from that immutable release head. Foreign origin, altered payload, configuration/source/dependency changes and unknown manifest drift do not obtain an exception. Ordinary consumers continue to require the evaluating binary's exact release templates. No RPC schema, producer authority or required CI recipe is added or relaxed.

## Versioned encoding-plane artifacts

`docs/conformance/json-v1.md` defines encoding profile1.0.0, with a machine-readable vector schema at `assets/schemas/interop-json-vectors.schema.json` and pinned raw inputs at `tests/fixtures/interop_json_vectors.v1.json`. Both consumers receive the same original text, never expected answers or a reserialized input. `accepted` and `invalid_json` describe decoding only. The existing `interop.project` result still labels caller-supplied data and `canonical_state_verified=false`. Numeric decoding does not promise arbitrary precision, canonical numeric hashes or authorization.

The accepted v0.154.0 package epoch (`0f44f780`) is integrated before encoding validation. The conformance harness obtains executable identity through the documented read-only `decapod system version` command; unsupported top-level version flags are not execution evidence. Native regeneration supplies the current release projections, while the independent decoder and all pinned raw inputs remain separate from authorization and full native admission.

## Scoped proof recovery diagnostics and workunit checkpoint refresh (#1892)

- **`qa verify recover` / `qa verify regen` failure JSON & stderr (`src/decapod/plugins/verify.rs`)**:
  - `SAFE_VALIDATION_SCOPES` includes `"repository_target_readiness"` and `"repository_local_git_target_readiness"`.
  - `SAFE_BLOCKER_LABELS` and `strip_error_wrappers` expose concrete `EXECUTION_STATE_CHANGED`, `EXECUTION_*_CHANGED`, `VALIDATION_HISTORY_TASK_STALE`, `VALIDATION_HISTORY_TASK_UNBOUND`, `TASK_*`, `TASK_JOURNAL_INCOMPLETE_HISTORY`, `WORKUNIT_*`, and `VALIDATION_LEASE_TTL_INSUFFICIENT` codes ahead of `READINESS_BLOCKED`, while filtering `VALIDATION_LEASE_TTL_LOW:` advisory lines on `stderr`.
  - Readiness blockers mirrored into `report.failures` (`"publication_readiness: ..."`) retain `stage = "readiness"` / `"post_validation_readiness"` and readiness scope when no non-readiness project gate failed.
- **Actionable execution-binding recovery (`src/decapod/core/trajectory/execution.rs`, `src/decapod/core/todo.rs`, `docs/agent/error-recovery.md`)**:
  - `verify_execution_binding` classifies `EXECUTION_STATE_CHANGED` into the changed dimension (`EXECUTION_POLICY_CHANGED`, `EXECUTION_TASK_CUSTODY_CHANGED`, `EXECUTION_MATERIAL_CHANGED`, `EXECUTION_PLAN_OR_INTENT_CHANGED`, `EXECUTION_GOVERNANCE_OR_TRAJECTORY_CHANGED`) and surfaces `decapod govern workunit checkpoint --task-id <id> --operation-id <id>` / `decapod govern trajectory checkpoint` so lease renewals or independent policy approvals can refresh active workunit custody without altering Git `HEAD` or historical `done` task completion timestamps.
- **Structured readiness-gate fallback on opaque `READINESS_BLOCKED` (#2128)**:
  - `core::validation_runtime::Blocker` includes an optional `failure_gate` field populated via `Blocker::at_gate(ReadinessGate)` when an opaque readiness error collapses to `READINESS_BLOCKED` in `core::validation_runtime::validate` / `run` or `run_current_workbranch_readiness_with` (`src/decapod/lib.rs`).
  - `src/decapod/plugins/verify.rs` defines compile-time `SAFE_READINESS_GATE_LABELS` (the 16 `READINESS_GATE_*` boundary codes) and extracts `failure_gate` strictly from structured `READINESS_BLOCKED` JSON blocker objects, never from free-form child `detail` text or `stderr`.
  - `build_safe_validation_diagnostic` treats `SAFE_READINESS_GATE_LABELS` strictly as fallback context: when any existing precise leaf blocker (including `READINESS_GATE_OVERRIDE_UNSUPPORTED`) is observed, the fallback gate label is suppressed while child-output redaction and full publication/historical-proof contracts remain unchanged.

## Configuration and badge surfaces (#1838, #1023)

- **`[governance].publication_deny_identifiers` (`src/decapod/cli.rs`)**: Optional string array in `.decapod/config.toml` (omitted when empty) listing literal identifiers blocked from authored commit messages and non-config diffs during `decapod validate`; private operator strings remain in untracked `.decapod/data/publication-deny.txt`.
- **`[init].readme_badge` (`src/decapod/cli.rs`, `src/decapod/lib.rs`)**: Boolean flag defaulting to `true`; when enabled, `decapod init` idempotently writes/updates the installed-version Decapod badge in `README.md` (unless `README.md` is missing, listed in `[governance].protected_paths`, or already links `assets/badge/decapod-governed.svg`).
- **Static SVG badge (`assets/badge/decapod-governed.svg`, `README.md`)**: Accessible flat SVG badge (`role="img"`, `aria-label="Decapod: governed"`) linked and documented in `README.md`.

## Houseboat CLI, Darkmatter Read-Only Snapshot, and TypeScript/Pi Interfaces

- **CLI (`decapod houseboat ...` wired in `src/decapod/cli.rs` & `src/decapod/lib.rs`)**:
  - `decapod houseboat status`: emits `decapod.houseboat.v1` JSON listing active Houseboat engine subsystems and issue mappings.
  - `decapod houseboat verify-darkmatter-snapshot --file <path>`: validates a `decapod.darkmatter-readonly-snapshot.v1` fixture for read-only flags, repository-bounded relative paths, cryptographic evidence digests, and intent-to-evidence traceability.
  - `decapod houseboat storage-benchmark --tasks <n>`: runs a local SQLite task/lease/compaction/GC/reclaim workload in an isolated temp directory and emits `decapod.storage-compaction-benchmark.v1` JSON with explicit `hosted_backend_status = "unavailable_local_only"` and `unknown_fields`.
  - `decapod houseboat verify-mooring [--file <path>] [--now-epoch <u64>]`: evaluates a `decapod.mooring-contract.v1` contract at a read boundary and prints the structured `MooringVerdict`.
- **Darkmatter Read-Only Contract (`docs/architecture/darkmatter-readonly-contract.md`, `tests/fixtures/darkmatter_readonly_snapshot.v1.json`)**:
  - Schema `decapod.darkmatter-readonly-snapshot.v1` mandates `read_only = true`, `mutation_endpoints_exposed = false`, `ui_generated_proof_allowed = false`, and repository-relative paths only.
- **TypeScript Binding & Pi Extension (`bindings/typescript/`, `packages/pi-decapod/`)**:
  - `DecapodClient` (`bindings/typescript/src/index.ts`): concurrent, `AbortSignal`-cancellable wrapper around `decapod` CLI/RPC with per-instance `cwd`, `agentId`, and `sessionPassword` isolation and zero `process.exit` calls.
  - `createPiDecapodExtension` (`packages/pi-decapod/src/index.ts`): captures raw human prompts separately from agent interpretation across model/harness switches, enforces preparation/pre-mutation/validation-admission gates without equating plan drafting to human approval, and classifies unobserved direct host writes as `outside_native_enforcement`.

## Wave 7 Shard A Interface & Contract Updates (#1079, #1122, #1047, #1134, #1388, #1672, #1879, #1890)

- **Canonical manifest path**: `.decapod/managed/.manifest.json` (`LOCAL_PROJECT_SPECS_MANIFEST`); legacy `.decapod/managed/specs/.manifest.json` remains readable via `project_specs::resolve_specs_manifest_path` until refreshed (`#1079`).
- **Pre-build validation surface (`decapod validate --pre-build` & CI `pre-build-validate`)**: Validates `.decapod/config.toml`, `.decapod/governance.json` (`claims`, `sections.plan`, `sections.trajectory`), `.decapod/managed/.manifest.json` JSON + 64-hex SHA-256 `repo_signal_fingerprint`/`config_input_hash`/`spec_input_hash`/file `content_hash`, and configured agent entrypoint `decapod-release` + 64-hex `decapod-fingerprint` markers (`#1047`, `#1134`).
- **Source-CI check IDs**: `pre-build-validate`, `selective-core-1`, `selective-core-2`, `selective-core-3`, `selective-core-status` (`Tests (core)`), `selective-cli-1`, `selective-cli-2`, `selective-cli-3`, `selective-cli-status` (`Tests (cli)`), and `selective-plugins` (`Tests (plugins)`).
- **Offline consumer and Rust library receipt scopes** (#2084). The reviewed next-hop carrier uses `supabase-consumer-fixtures` in the existing `Supabase consumer (offline fixtures)` job and `core-library` in `Tests (Rust library)`. Both use locked Cargo with the Supabase feature, isolated Git settings, and a private umask. The exact workflow digest selects these two receipt keys. The currently accepted carrier uses its combined `supabase-consumer` receipt.
- **Configured strict preflight carrier (`.decapod/config.toml`)**: `[proof].validation_buildkite_preflights = false` and `[proof].validation_github_actions_preflights = true` with `[proof.required_profile].id = "decapod.pr-readiness.v1"` and reconciled `reviewed_sources_digest` (`#1890`).

## Hardening & Security Boundary Interface Updates (#1936, #1964)

- **Host Container Signer (`src/decapod/core/container_signer.rs`)**: `ContainerSignerPolicy::sign_request` enforces exact origin authority (`extract_origin_relative_path`, returning `CONTAINER_SIGNER_ORIGIN_DENIED` on suffix/port/userinfo/fragment smuggling) and exact allowlisted gateway/PostgREST paths (`/functions/v1/decapod-onboarding/cloud-{query,batch,control}`, `/rest/v1/rpc/{dactyl_query_v1,dactyl_batch_v1,propodus_proof_acceptance_v1,propodus_proof_acceptance_get_v1}`, returning `CONTAINER_SIGNER_OPERATION_DENIED` on prefix/traversal paths).
- **LCM Index Rebuild (`src/decapod/plugins/lcm.rs`)**: `rebuild_index(store, validate)` preserves its JSON envelope (`status`, `validated_count`, `error_count`, `errors`) while guaranteeing no `originals_index` mutation when `error_count > 0` and atomic replacement otherwise.

## Egress Inventory & Model Download Interface Guarantees (#1944)

- **`model_assets::download_public_asset` (`src/decapod/core/model_assets.rs`)**: Rejects undeclared hosts, plaintext `http://`, `@`-userinfo, URL fragments, and invalid authority ports via `trust_egress::validate_egress_url(url, &[])` with `io::ErrorKind::Other` before filesystem writes or `/usr/bin/curl` execution.
- **Propodus curl transport** applies the declared egress inventory and loopback policy in every build. Builds with `supabase-cloud` also declare the host from the Dactyl default connector origin.
- **Dactyl task claim status** can read live custody in `supabase-cloud` builds. Its persisted custody fallback remains available when the live connector is disabled at compile time.
- **`docs/trust-and-egress-inventory.md`**: Lists all reviewed outbound `curl`/`gh` sinks (`validate.rs`, `workspace_publication.rs`, `snapshot_provider/{mod,public_buildkite}.rs`, `model_assets.rs`, `propodus.rs`, `rpc.rs`, `lib.rs`) alongside `container_signer.rs` and `derived_release_driver.rs`.

## CLI, Config, and Provider Contract Additions (#2866-#2871, #2874, #2875, #2882)

- **Zero-CLI pre-PR GitHub Issue contract-transition carrier (`decapod govern policy contract-transition consume --github-issue <ISSUE_NUMBER>`, `#2882`)**:
  - Adds `--github-issue <ISSUE_NUMBER>` to `ContractTransitionSubcommand::Consume` (mutually exclusive with `--github-pr`, `--cloud-decision-id`, `--cloud-lookup`, `--receipt`; requires `--path` and `--reason`), `ContractTransitionConsumeCarriers`, `consume_contract_transition_receipt_with_carriers`, `authority_basis = "github_issue_comment"`, and additive optional `github_issue_number` / `github_comment_id` fields on `VerifiedReceiptDetails` and `ConsumedTransitionReceipt`.
  - Fail-closed diagnostics: `GITHUB_ISSUE_APPROVAL_REPO_UNSUPPORTED`, `GITHUB_ISSUE_APPROVAL_REPO_MISMATCH`, `GITHUB_ISSUE_APPROVAL_IS_PR`, `GITHUB_ISSUE_APPROVAL_INVALID`, `GITHUB_ISSUE_APPROVAL_IDENTITY_CHANGED`, `GITHUB_ISSUE_APPROVAL_NOT_FOUND`, `CONTRACT_TRANSITION_GITHUB_ISSUE_METADATA_MISSING`.
  - Legacy `decapod govern policy contract-transition sign` accepts both 83-byte PKCS#8 v2 and 48-byte PKCS#8 v1 Ed25519 DER private keys (`#2867`) after verifying the derived public key against trusted signers.

- **Maintainer signer CLI (`decapod govern policy maintainer-signer {init, status}`, `#2867`)**:
  - `init --key-id <id> [--key-out <path>] [--repo-signers] [--force] [--format json|text]`: generates a `0600` PKCS#8 DER Ed25519 private key strictly outside the repository checkout / `.git` common dir and writes its 64-hex public key to `~/.config/decapod/maintainer-signers.json` (or `.decapod/repository-policy-signers.json` with `--repo-signers`), preserving existing `keys` and `webauthn_keys`. Fails closed with `MAINTAINER_SIGNER_AGENT_CALLER_DENIED` whenever `DECAPOD_AGENT_ID` is set or `--key-id` matches an agent handle.
  - `status [--format json|text]`: inspects trusted Ed25519 and WebAuthn signer inventories across host and repository stores without creating `.decapod/` state.
- **Validation disk headroom config (`[workspace].validate_headroom_bytes`, `#2869`)**: Optional `u64` margin added on top of the committed host reserve (`32 GiB` default or committed `min_free_bytes`, honoring `min_free_bytes = 0` explicit opt-out) checked at `decapod validate` startup preflight (`WORKSPACE_DISK_SPACE_LOW` / `WORKSPACE_DISK_SPACE_UNAVAILABLE`).
- **Advisory CI jobs config (`[proof].advisory_ci_jobs`, `#2870`)**: Optional list of exact GitHub Actions job display names accepted on the target base commit (candidate modifications fail closed with `ADVISORY_CI_JOBS_NOT_ACCEPTED`). Never downgrades any job present in the required catalog; non-success advisory runs emit `stage=advisory_job_warning` diagnostics and `TerminalSourceRuns::advisory_warnings()`.
- **Sealed failed-jobs rerun & mixed-attempt artifact selection (`#2870`)**: `AuthorizedGithubWorkflowRerun::new_failed_jobs` authorizes `POST /repos/{owner}/{repo}/actions/runs/{run_id}/rerun-failed-jobs`; `GithubWorkflowInventory::{artifact_selection_for_attempt, download_artifacts_batch_for_attempts}` bind per-job `run_attempt` (`1..=run.run_attempt`) into `ArtifactFiles.origin`.
- **Dual-root Pass 1 diagnostic field (`#2871`)**: `dual-root-base-<N>.diagnostic.json` records `excluded_candidate_only_paths` listing net-new candidate-only `*_test.go` files removed from the Pass 1 snapshot.
- **Migration docs (`docs/agent/config-schema.md`, `#2866`)**: Documents `$TMPDIR/decapod-locks/state-migrate-<repo-hash>.lock` and `<parent>/<repo>.decapod/.local/witnesses.db` (`host_kv_meta`, namespace `state_migration`) as the live checkpoint/receipt storage.
- **Darkmatter/Cloud `todo` JSON envelope contract (`src/decapod/core/todo_state.rs`, `docs/agent/config-schema.md`, `#2875`)**: `decapod todo` JSON responses emit `"backend": "darkmatter"` when `[repo].backend` resolves to hosted Memoria Cloud (`"darkmatter"` or CLI alias `"cloud"`, routing via `/functions/v1/decapod-onboarding/cloud-control` `memoria_write`/`memoria_read` and honoring loopback `DECAPOD_CLOUD_TEST_ORIGIN` under `DECAPOD_TEST_MODE=1`) and preserve `"backend": "state"` for local Git sidecar repositories.

## Native cloud history (#2872)

Use `MemoriaCloudDriver::observe_ref` to retain a target and generation together. Pass that original observation to `execute_multi_ref_cas_at` for each existing ref. The older OID-only entry point retains its original comparison semantics. File reads and listings select the stored revision format, including historical manifests.

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- CLI/RPC/protocol surfaces (27): `assets/tools/laya-native/src/lib.rs`, `assets/tools/laya-native/src/main.rs`, `bindings/typescript/README.md`, `bindings/typescript/native/Cargo.lock`, `bindings/typescript/native/Cargo.toml`, `bindings/typescript/native/build.rs`, `bindings/typescript/native/src/lib.rs`, `bindings/typescript/package.json`, `bindings/typescript/src/index.ts`, `bindings/typescript/src/node-env.d.ts`, `bindings/typescript/test/client.test.ts`, `packages/pi-decapod/README.md`, `packages/pi-decapod/package.json`, `packages/pi-decapod/src/index.ts`, `packages/pi-decapod/test/pi_extension.test.ts`, `src/decapod/cli.rs`, (+11 more)
- Manifest authority path: `.decapod/managed/.manifest.json`
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `bc97c9212ee81dfae5fc0bde8bf9a8647cef82d1b1bb2384c9a96115936f71c3`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (14 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (44 files), `bindings/` (9 files), `docs/` (4 files), `examples/` (1 files), `packages/` (4 files), `src/` (389 files), `tests/` (409 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->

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
  - `peer.integration.evaluate`: evaluates `PeerContribution[]` against exact `ComposedCandidate` (`base_sha`, `composed_head_sha`, `composed_tree_sha`, `composed_checks`, `accepted_criteria`) into `ComposedIntegrationVerdict`.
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
