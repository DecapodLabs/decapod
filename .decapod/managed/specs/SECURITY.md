## Fail-Closed Tag Drift (#2582), Workstream Consolidation Custody (#2830) & Slot Isolation Boundaries (#2948)

- **Strict remote tag equality without silent mutation (`#2582`, `src/decapod/core/snapshot_provider/snapshot.rs`)**: `verify_remote_tags` never silently ignores remote tag drift, never mutates local Git refs behind the caller's back, and continues rejecting unfetched remote tags (`wrong_remote_ref_base_tags_and_midflight_race_never_adopted`), unauthorized local tags, and rewritten tag object IDs fail-closed. Only exact remote-only subsets emit the `git fetch origin --tags` hint; local unpublished and mismatched tags never misguide operators into fetching.
- **Fail-closed workstream consolidation custody (`#2830`, `src/decapod/core/governance_document.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`)**: Default `reconcile-merge` always rejects distinct unaccepted workstreams (`GOVERNANCE_MERGE_AUTHORITY_CONFLICT`). Explicit `--consolidate-workstreams` refuses empty reasons (`GOVERNANCE_CONSOLIDATION_REASON_REQUIRED`), mismatched `HEAD`/`MERGE_HEAD` identities (`GOVERNANCE_CONSOLIDATION_IDENTITY_MISMATCH`), conflicting `target_base`, conflicting claim edits, dropped Living Specs headings (`SPEC_HEADING_REGRESSION`), or any parent lacking an unbroken `inspect_checkpoint_history` chain (`GOVERNANCE_CONSOLIDATION_UNPROVEN_WORKSTREAM`), always clears `sections["validation"]` so proof must be re-established on the merged tree, and preserves `ours.checkpoints` verbatim while recording an immutable `WorkstreamConsolidation` audit trail.
- **Scoped OS `flock` slot release (`#2948`, `src/decapod/core/validate_slot.rs`, `src/decapod/lib.rs`, `src/decapod/validation_scope.rs`)**: Releasing the host-local compute slot via `release_before_remote_wait` occurs strictly after local preflight succeeds and strictly before remote provider polling, never weakens local validation serialization in `run_validate_command_local`, clears lockfile metadata before `std::process::exit(1)` on fast-fail gates, and preserves `INV-DAEMONLESS` (pure OS kernel `flock`, zero background daemons).

## Exact-Identity Requirement Matching & Non-Authoritative Observation Boundaries (#2952)

- **Zero substring spoofing, zero unverified met-obligation discharge, and zero caller override (`#2952`, `src/decapod/core/observability_projections/qualification.rs`, `src/decapod/core/observability_projections/validation_plan.rs`)**:
  - Prefix/substring IDs (`R10`, `archive-R1`), display prose mentioning a requirement ID, and ambiguous normalization aliases (`R10` vs `r10`) can never satisfy an accepted requirement on either `validation_plan` or `qualification` (`CurrentApplicability::ObligationMismatch`, `UNCOVERED_ACCEPTED_REQUIREMENT`, `AMBIGUOUS_REQUIREMENT_ALIAS`).
  - Canonical `obligations` rows marked `met` without applicable current proof references (`required_proofs` empty, referencing unproven/invalidated/challenged claims, or carrying a stale `state_commit_root`) fail closed with `OBLIGATION_MET_WITHOUT_CURRENT_PROOF` and `CurrentApplicability::ObligationMismatch`.
  - Caller-supplied queries cannot narrow accepted plan criteria, cannot create proof or upgrade a failed check via mapping restoration, and cannot overwrite persisted trajectory check attempts or disclosures (`CONTRADICTORY_CHECK_DISCLOSURE`); unknown assertion counts (`observed_assertion_count == None` under `required_min_assertion_count > 0`) supply zero count evidence (`UNKNOWN_ASSERTION_COUNT`), unbound declared checks stay `"unobserved"` rather than inheriting another check's pass, and list order never infers the responsible task.
  - All observation surfaces (library, CLI, RPC, HTTP) remain strictly read-only (`read_only = true`, `authoritative = false`), produce zero repository or SQLite mutations, confer zero admission authority or readiness credit, and preserve exact requirement discharge checks on the consuming completion path (`obligation_ledger::build_completion_report_4d_with_convergence`).

## Inline Heartbeat Custody Fencing (#2907), Merge Spec Regression Prevention (#2909) & Normalization Fail-Closed Boundaries (#2898)

- **Strict same-holder, same-generation lease fencing & `INV-DAEMONLESS` (`#2907`, `src/decapod/core/todo.rs`, `src/decapod/core/todo_state.rs`, `src/decapod/core/snapshot_provider/automatic.rs`, `src/decapod/core/validation_runtime/snapshot.rs`)**:
  - Inline poll-loop renewal never spawns background threads or daemons (`INV-DAEMONLESS`), never acquires an unheld lease, never rotates `lease_generation`, and never renews `LocalProvisionalOffline` leases.
  - Both SQLite (`heartbeat_claim_lease_for_authenticated_actor_at` with `Some(expected_generation)`) and sidecar (`FrontierTodoStore::heartbeat_lease` multi-ref CAS after `fetch_control_refs()`) fail closed with `TASK_LIFECYCLE_CUSTODY_CHANGED` on any holder change, generation bump, explicit release, or expiry, preserving foreign actors' active leases untouched.
- **Fail-closed Living Specs section retention during merge reconciliation (`#2909`, `src/decapod/core/project_specs.rs`, `src/decapod/core/governance_document/merge_reconcile.rs`)**:
  - `reconcile_merge` refuses to write `.decapod/governance.json` if any accepted-base `

## ` heading in `.decapod/managed/specs/*.md` was silently dropped in the working tree, preventing accidental erasure of institutional architecture/security specifications during 3-way conflict resolution unless explicitly opted in via `--allow-dropped-spec-headings`.
- **Fail-closed POSIX wildcard & exemption path normalization (`#2898`, `src/decapod/core/trajectory/execution.rs`, `src/decapod/core/validation_history.rs`)**:
  - `normalize_governed_pattern` rejects `?`, `[`, and `]` so unsupported POSIX character classes or single-char wildcards never degrade silently into literal string matching; `normalize_exemption_rel_path` strips benign leading `./` prefixes while continuing to reject bare `./`, NUL bytes, and `../` parent traversal before Git-diff exemption verification.

## Fail-Closed Bounded Checkout Observation Ceilings (#2908)

- **Strict `INV-BOUNDED-VALIDATE` ceiling & zero timeout-as-pass (`src/decapod/core/workspace.rs`, `src/decapod/core/authoring.rs`)**:
  - `DECAPOD_OBSERVE_CHECKOUT_TIMEOUT_SECS` clamps strictly to `[15, 180]` seconds and ignores `0`, negative, or non-numeric overrides (falling back to the bounded `15s` native or `45s` container/load default), preventing unbounded hangs.
  - A timed-out `git worktree list --porcelain -z` or checkout probe ALWAYS fails closed (`Err(CheckoutObservationTimeout)` -> `AUTHORING_CHECKOUT_UNVERIFIED: TIMEOUT_UNDER_LOAD` in `authoring.rs`, `registered = false` in `observe_checkout()`) and never passes as a verified registered worktree.
  - Genuine unregistered directories, symlink aliases, protected branches, main checkouts, and actual branch/worktree mutations between observations continue failing closed with exact `AUTHORING_CHECKOUT_UNVERIFIED` or `AUTHORING_CHECKOUT_CHANGED` errors without `TIMEOUT_UNDER_LOAD`.

## Path-Bound Workflow Digest Custody & Fail-Closed Release Asset Publication (#2642, #2849, #2879, #2910)

## Release publication boundary (#2642, #2849, #2879)

- **Least-privilege release parity container execution (`assets/tools/verify_release_cli_parity.sh`, `#2910`)**: `--docker-image` probes drop container root execution by passing `--user "$(id -u):$(id -g)" -e HOME=/tmp` against `umask 077` host-owned bind mounts (`/probe:ro`, `/run_probe.sh:ro`, `/out:rw`), preserving read-only binary/script isolation and unprivileged cleanup without weakening `RELEASE_CLI_PARITY_FAILED` enforcement or mutating `.github/workflows/release.yml`.
- **No untrusted workflow widening (`src/decapod/core/readiness_profile.rs`)**: `DOCKER_TIMEOUT_WORKFLOW_DIGEST`, `RELEASE_CLI_PARITY_WORKFLOW_DIGEST`, and `DRAFT_GATED_RELEASE_WORKFLOW_DIGEST` are each bound strictly by exact SHA-256 and exact repository path (`.github/workflows/ci.yml` or `.github/workflows/release.yml`). Any 1-byte tamper, path replay onto another workflow, or omission of paired `.github/workflows/release-images.yml` fails closed with `ControllerContractUnsupported` or `MissingSource`, and PR readiness obligations/exclusions remain unchanged.
- **No zero-asset public releases (`tests/fixtures/release-draft-gated-2879.yml`, `#2879`)**: `host` verifies all four platform `.tar.xz` archives, their `.sha256` checksums, and `dist-manifest.json` before invoking `gh`, uploads assets (or creates `--draft` with assets) before checking `gh release view --json assets --jq '.assets | length'`, and flips `--draft=false` only after verified non-zero asset presence — ensuring upload failures or missing artifacts leave the release in draft rather than publishing a public zero-asset release. `.github/release.toml` remains unchanged during Step 1 so live releases cannot deadlock in draft prior to Step-2 workflow activation.
Controller admission remains bound to the reviewed workflow path and digest. The archive probe hashes the selected file directly and never opens a path supplied by a checksum record. The host requires nonempty staged inputs, a successful upload or draft creation, and an asset count at least as large as the staged set. A count alone cannot prove remote byte identity. The public readback must check each archive independently.

## Plane 4 Witness Storage Integrity, Forensic Custody (#2885) & Entrypoint Tamper Boundaries (#2883)

- **Zero WAL/`-shm` shared-memory mmap & fail-closed corruption detection (`#2885`, `src/decapod/core/witness_store.rs`, `src/decapod/plugins/doctor.rs`, `src/decapod/lib.rs`)**: Plane 4 host witness storage (`witnesses.db`) never operates in SQLite WAL mode, eliminating cross-VM `virtiofs` page-0 zeroing while serializing cross-process access via advisory `flock` (`witnesses.db.lock`) held until after the SQLite connection closes. Read-only diagnostics (`doctor`, `state status`, `state witness inspect`, `data database {inspect,verify}`) never swallow corruption into `0` counts or `[PASS]` statuses and never mutate corrupt bytes; `recover_witness_db` refuses overwriting healthy stores (`WITNESS_DB_ALREADY_HEALTHY`) unless `--force` is supplied, refuses overwriting an existing quarantine destination (`WITNESS_QUARANTINE_CONFLICT`), and SHA-256-verifies forensic copies before clearing corrupt live files (`INV-STORE-BOUNDARY`).
- **Strict cryptographic release-bound prior template recognition (`#2883`, `src/decapod/core/historical_entrypoints.rs`, `src/decapod/core/entrypoint_integrity.rs`, `src/decapod/core/entrypoint_integrity/history.rs`)**: Only exact published canonical template bodies (`v0.200.0..=v0.206.2` and `previous_prompt_safety_template`) paired with a valid semver release and exact matching SHA-256 `fingerprint_for_payload` are recognized. Self-computed fingerprints over hand-edited bodies, forged fingerprints over canonical bodies, un-refreshed stale `0.206.x` candidate `HEAD`s, and self-hosted Decapod source-history mismatches all continue to fail closed.

## Formal Factory Trust, Isolation & Fail-Closed Boundaries (#2661, #2589, #2588, #2578, #2868)

- **No self-attestation, empty-obligation, legacy-write, or text-similarity shortcut for intent alignment (`#2661`, `src/decapod/core/trajectory.rs::{compute_intent_alignment_verdict, write_trajectory, append_instruction}`, `src/decapod/core/governance_document/merge_reconcile.rs::merge_trajectory_section`)**: Nonempty `original_intent` / `derived_intent`, verbatim copies, paraphrases, empty `required_obligations`, `AlignmentEvidenceKind::MakerSelfTest`, and `AlignmentEvidenceKind::TextSimilarityOrSummary` can never produce `TrajectoryVerdict::Supported`. Writing, mutating, or 3-way-merging intent changes onto a legacy `1.1.0` trajectory upgrades it to `1.2.0` so mutating `derived_intent` to a contradiction can never retain legacy `Supported`, editing `derived_intent` or advancing the accepted source revision invalidates prior support immediately, and unqualified contradictions cannot override qualified independent `Preserved` criteria.
- **Anti-stagnation-reset, unkeyed-stop preservation & trace integrity (`#2589`, `src/decapod/core/obligation_ledger.rs`, `src/decapod/core/governed_transition.rs`, `src/decapod/core/sidecar_state.rs`)**: Presentation-only recovery hint wording is excluded from `StagnationTracker::governed_fingerprint` and `derive_obligation_ledger` `state_fingerprint`. Distinct stops on the same head—including unkeyed `attempt_id: None` stops—never silently collapse, `record_transition_durable` returns the exact persisted `event_id`, `decide_governed_transition` withholds completion on blank `event_id` or `destination`, `PendingAttempt` rejects blank identity/incomplete `StateIdentity`, refuses to let malformed non-digest noise overwrite a `Completed` attempt or re-enable `can_retry()`, zeroes `remaining_attempts` (keeping `can_retry() == false` even after readback) on conflicting valid completion hashes, never falsely expires deadlines on malformed pre-deadline evidence, requires digest-backed readback via `record_readback_confirmed`, and cloud trace writes fail closed (`NotImplemented`).
- **Strict separation of live delegation from accepted work scope & path traversal containment (`#2588`, `src/decapod/core/trajectory/execution.rs::{evaluate_effect_boundary, adopt_scope_edit, normalize_governed_path, normalize_governed_pattern}`)**: Strict concrete path normalization rejects `..` traversal, leading `/`, NUL bytes, backslashes, glob metacharacters (`*`, `?`, `[`, `]`), and empty `target_paths`, while `normalize_governed_pattern` (collapsing consecutive `**`) and iterative `O(n * m)` DP `match_glob_segments` handle benign `./`, `//`, trailing `/`, root `"."`, and `*`/`**` globs consistently (fail-closed on any unnormalizable pattern) across `AcceptedConstraint`, `LiveDelegationGrant`, `adopt_scope_edit`, `plan.constraints.forbidden_paths`, and `trajectory.repo_scope`. Unused or broad live delegation permissions never expand `AcceptedWorkScope` (`EffectBoundaryAction::WithholdOutOfScopeWork`), grants require non-empty `grant_id`, matching `required_holder`, non-self-minting (`holder != actor`), and matching non-empty `policy_revision`, `evaluate_effect_boundary` cross-checks the returned `ExecutionCheckpoint` (`task_id`, live claimed task custody for `request.actor`, `repo_scope`, `active_boundaries`, plan `forbidden_paths`) and withholds on `ProofJudgment::Failed` regardless of `policy_requires_independent_verdict`, and `adopt_scope_edit` validates non-empty owner/actor/proposal/distinct revisions, rejects empty `constraints`, blank `added_actions`, and empty no-op edits, and validates pattern safety.
- **Claim-level verifier independence & blinded verdict immutability (`#2578`, `src/decapod/core/governed_transition.rs::{judge_verifier_integrity, qualify_claim_independence, RecordedIndependentVerdict}`)**: Empty required-axis lists and single observations reused across multiple `IsolationAxis` requirements (including `sha256:`-stripped or case-varied duplicates) fail closed; the union of policy and caller isolation axes is enforced; state completeness (`Unknown`) and policy/verdict state freshness (`Stale`) are enforced before recorded-verdict failure checks so stale failures never override repaired states as `Failed`; blank `envelope.verifier_identity`, all six attribution roles, trimmed non-empty actor/revision/delegation fields, maker/reviewer/evaluator/delegating-`human_principal` conflict checks (including `EVALUATOR_SELF_DELEGATED_PRINCIPAL` and `REVIEWER_IS_DELEGATING_PRINCIPAL`), `requires_routine_human_approval`, current-state `RecordedIndependentVerdict::Failed` (even when `policy.require_independent_verification == false`), and a mandatory blinded `ProofJudgment::Proven` `RecordedIndependentVerdict` are enforced; and post-verdict disclosure cannot mutate a recorded verdict.
- **Target-bound sidecar verification credit, explicit-reference revocation & Git-verified release exemptions (`#2868`, `src/decapod/core/validation_history.rs::{lookup_for_target, lookup_current_workunit, current_workunit_proof, evaluate_target_verification_status}`)**: Verification receipts in `refs/decapod/governance/verification` bind credit strictly to their exact target commit/workunit (never transferable to another target sharing byte-identical `.decapod/governance.json`), enforce sidecar revocation/supersession and `requirement_binding` even on explicit `(sha, record_id)` references in `current_workunit_proof`, prioritize `VALIDATION_HISTORY_REVOKED` over `VALIDATION_HISTORY_SUPERSEDED` (and both over `TARGET_SCOPED_PROOF_REJECTED`) across all matching disposition events, fail closed to `TargetVerificationStatus::Unavailable` on invalid SHAs, corrupt/tampered sidecar digests, unavailable sidecars, or unsupported cloud backends, and authorize `TargetVerificationStatus::AuthorizedExemption` only after verifying Git commit ancestry and exact equality between normalized `claim.changed_paths` and actual `git diff --name-only base..sha` paths against non-empty accepted policy identity.

## Scoped Containment Authority Boundaries (#2880)

- **Authority non-enlargement & lifecycle non-restoration (`#2880`, `src/decapod/core/action_admission/scoped_containment.rs`)**: Only independently verified authorities can modify effective containment scope (`UNAUTHORIZED_DISPOSITION`); `ScopedRestriction` cannot widen `allowed_action_classes` or `allowed_write_subpaths` beyond `BoundaryPolicy` (`RESTRICTION_ENLARGES_PERMISSIONS`); retired scopes cannot be revived (`RETIRED_SCOPE_IMMUTABLE`); process exit, service restart, transport reconnect, lease rotation/expiry, handoff, duplicate delivery, and delayed acknowledgments never silently restore revoked or held authority.
- **Anti-conflation & lost-reply safety (`#2880`)**: Delivery acknowledgments never prove target application, never downgrade acted/verified operations, and never renew custody (`apply_delayed_acknowledgment`). Unknown or stale target observations remain `UnresolvedPendingReconciliation` with zero automatic retry or destructive cleanup; duplicate or conflicting target effects open `ScopedInvestigationRequired` even when final bytes match expected; reauthorization after `AuthorizedRelease` requires fresh independent evidence.

## Shared-Obligation Required-Result Completeness & Anti-Omission Boundaries (#2895)

- **Intent-bound expected result set (`src/decapod/core/peer_collaboration.rs::evaluate_composed_integration`)**: The required result set is derived strictly from `candidate.accepted_criteria[*].required_results` bound to `candidate.intent_ref`. Workers cannot shrink the expected set by omitting a contribution, repeating a satisfied contribution, or submitting optional non-required results; unauthorized `IntentResultAmendment` payloads (missing concrete principal, `authorization_ref`, `reason`, or matching `intent_ref`) fail closed with `UnauthorizedIntentAmendment` without mutating `effective_required_results`.
- **Anti-staleness, anti-supersession, and explicit conflict resolution**: Superseded contributions (`ContributionResultStatus::Superseded` or explicitly superseded by an authorized replacement), contributions carrying stale `intent_ref`, `base_sha`, `candidate_head_sha`, or failing/mismatched local check bindings (`StaleRequiredResultCandidate`), and unresolved multi-variant conflicts (`ConflictingRequiredResults`) can never discharge a shared obligation. Verdicts and canonical `verdict_digest` hashes are order-invariant across contribution permutations, and a failing composed check always blocks discharge even when all required results are present.

## Bounded Fail-Closed Timeout Ceilings (#2901) & Read-Only Canonical Local Target Drift Boundaries (#2682)

- **Strict `INV-BOUNDED-VALIDATE` ceiling & fail-closed integrity (`#2901`, `src/decapod/core/validation_runtime/local_preflight.rs`, `src/decapod/core/entrypoint_integrity/history.rs`, `src/decapod/core/validation_runtime.rs`)**:
  - `DECAPOD_LOCAL_PREFLIGHT_FMT_TIMEOUT_SECS` (`[5, 300]s`) and `DECAPOD_GIT_CAT_FILE_TIMEOUT_SECS` (`[15, 300]s`) reject `0`, negative, non-numeric, and oversized values from disabling or exceeding bounded ceilings.
  - Timeouts (`LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD`, `ENTRYPOINT_COMMIT_DISCIPLINE: TIMEOUT_UNDER_LOAD`) ALWAYS fail closed and never skip formatting or entrypoint commit-discipline checks; clean-commit `rustfmt` deduplication requires verified `HEAD^{commit}`, `HEAD^{tree}`, and empty `git status --porcelain=1` within the same process and can never grant readiness authority.
- **Root isolation & drift refusal on `canonical_local_target = true` (`#2682`, `src/decapod/core/workspace.rs`, `src/decapod/core/validation_runtime/repository_host.rs`, `src/decapod/core/validation_history.rs`)**:
  - `resolve_canonical_local_target_oid` executes purely read-only local Git reads (`protocol.allow=never`, `GIT_NO_REPLACE_OBJECTS=1`, `GIT_GRAFT_FILE=/dev/null`, `env_clear()`) and never mutates `refs/heads/<target>` or the root checkout (`INV-ROOT-ISOLATION`).
  - Only strict ancestry (`local != origin && is_ancestor(local, origin)`) resolves to `refs/remotes/origin/<target>`; revoked local policy still fails closed with `LOCAL_TARGET_POLICY_UNACCEPTED`, base movement mid-validation still fails closed with `STALE_ACCEPTED_BASE`, and local-ahead or diverged branches always fail closed with `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT`.

## Marketplace plugin workflows

`bind_run_operation` rejects conflicting envelope and flag identities before requesting runtime authorization. `parse_run_params` limits stdin reads to the RPC byte budget plus one byte for overflow detection. The full request must still satisfy `PluginRpcRequest::validate`. The test suite uses explicit fixture paths and never searches a developer account for installed plugins.

## Consolidated Security Boundaries (Public Hygiene, Archived/Migrated Prerequisites, Egress Inventory & SDK Admission Separation)

- **Public/private disclosure enforcement (`tests/doc_alignment.rs::test_public_docs_selective_disclosure_boundary`, `#2802`, `#2856`)**: Public source, test fixtures, documentation, and Living Specs contain zero private repository URLs, internal server paths, or private issue references.
- **No bare-frontier or migrated-no-proof prerequisite bypass (`src/decapod/core/sidecar_state.rs::{verify_dependencies_for_completion, ensure_dependency_satisfied_for_completion}`)**: Both completion closure paths verify prerequisite receipts against cold archive truth rather than trusting `frontier.completed_ids`, rejecting unfinished archives (`UNRESOLVED_DEPENDENCY`), claimed-only completions, and migrated no-proof receipts (`VALIDATION_HISTORY_DEPENDENCIES_BLOCKED`).
- **Egress inventory & SSRF sentinel scoping (`docs/trust-and-egress-inventory.md`, `tests/trust_egress_gate.rs`)**: Every network-touching module (`workspace_diagnostic.rs`, `workspace_gc.rs`) is explicitly registered in the trust-and-egress inventory; only RFC 2606 `.invalid` test sentinels, schema URI `slsa.dev`, and the `ADVERSARIAL_SSRF_VECTORS` negative-control table in `extension_sdk.rs` are exempted from live egress rejection.

## Non-Authoritative `context.resolve` Display Projections & Fail-Closed Expansion (#2822)

- **Strict non-authority boundary (`src/decapod/core/context_display.rs::{is_display_only_projection, reject_display_only_for_authority, verify_context_resolve_receipt}`, `src/decapod/lib.rs::parse_rpc_request`)**:
  - `display_only: true` envelopes are strictly presentation views derived from an already authorized, redacted reply. They can never authorize an action, satisfy a check, pass original receipt hash verification (`ContextDisplayError::DisplayOnlyNotAuthoritative`), or be accepted as RPC requests via `decapod rpc --stdin` (`CONTEXT_DISPLAY_NOT_AUTHORITATIVE`).
  - Original receipt hashes (`receipt.outputs_hash`, `receipt.inputs_hash`) continue to commit to the complete unprojected `result` and request `params`; an unexpanded `reply` missing deduplicated `result/scoped_fragments` fails `ReceiptOutputsHashMismatch` until independently expanded and verified.
- **No general-purpose reference interpreter & strict ambiguity rejection (`src/decapod/core/context_display.rs::{parse_json_value_strict, expand_context_resolve_display, CONTEXT_RESOLVE_SAME_REPLY_COPIES}`)**:
  - Same-reply sharing is restricted exclusively to a fixed, acyclic, code-owned allowlist of `(destination, source)` pairs and never interprets `$ref` keys or instructions inside caller/user text.
  - Duplicate JSON object keys, excessive nesting depth (`> 64`), oversized payloads (`> 512 KiB`), trailing tokens, extra/missing envelope keys, disallowed or duplicate references, missing/null sources, pre-existing destinations, minimal-tier or error inner replies, and differing citations, revisions, permissions, visibility, staleness, denied status, array order, multiplicity, whitespace, number types, or unknown fields all fail closed or refuse sharing.

## Sidecar Plane 4 Witness Evidence Resolution (`#2851`)

- **Sidecar-aware causal witness lookup & lock path (`src/decapod/core/action_admission.rs::{load_local_security_evidence, run_action_store_tx}`, `src/decapod/core/state_runtime.rs::witness_db_path_for_store`)**: Both `load_local_security_evidence` and `run_action_store_tx` resolve the Plane 4 `witnesses.db` path via `state_runtime::witness_db_path_for_store(store_root)` (`<parent>/<project>.decapod/.local/witnesses.db` in sidecar mode, falling back to `.decapod/data/witnesses.db` for legacy SQLite repos) instead of hardcoding `store_root.join(WITNESS_DB_NAME)`. Fresh sidecar repositories initialized under `host_mediated` or `oci_confined` no longer early-return empty security evidence or emit false `SECURITY_UNWITNESSED_MUTATION` failures when `.decapod/data/witnesses.db` is absent, while legacy non-sidecar stores remain unchanged.

## Cold Archived-Task Non-Discoverability, Non-Fallback Advice Trace & Owner-Reserved A→B→A Decision Authority (#2811, #2737, #2494)

- **Restricted archived-task non-discoverability & incomplete-history honesty (`#2811`, `src/decapod/core/sidecar_state.rs::resolve_archived_task_exact`, `ArchivedTaskReadScope`, `ExactArchivedTaskOutcome`)**:
  - When `ArchivedTaskReadScope.allow_restricted == false`, a restricted cold task entry returns normalized `UnavailableOrRestricted` (never revealing existence, status, timestamps, or proof metadata) and cross-repository probes whose `expected_repo_name` mismatches fail closed without disclosing foreign task IDs.
  - Missing, corrupt, or truncated cold indexes never masquerade as `AuthoritativeMiss`; they fail closed to `IncompleteHistory` with explicit rebuild guidance (`rebuild_task_archive_index`), while migrated no-proof receipts remain strictly distinct (`ArchivedTaskDisposition::MigratedTerminalNoProof`) from verified completion receipts (`CompletedWithProof`).
- **Zero-initialization, no-fallback advice tracing & withheld-intermediate protection (`#2737`, `#2788`, `#2765`, `src/decapod/core/observability_projections/source_provenance/knowledge_trace.rs`, `src/decapod/plugins/memoria_bridge.rs::RepoMemoriaStore::trace_source`)**:
  - `decapod data knowledge trace` executes pre-startup and strictly read-only without creating or migrating `decapod.db`, `.decapod/memoria/`, or `<repo>.decapod`, and never falls back to legacy SQLite when `.decapod/memoria/` is configured but unavailable.
  - Restricted or revoked Memoria records and withheld intermediate dependencies never leak restricted body contents or claim zero affected work (`coverage_incomplete = true`, `withheld_intermediate_detected = true`), and presentation changes (`presentation_id`) never mint new revisions, applications, or corroboration.
- **Owner-reserved A→B→A authority, consent-digest binding, race fencing & audit non-fabrication (`#2494`, `src/decapod/core/decide_compat.rs`, `src/decapod/core/decide_compat/governed_lineage.rs`, `src/decapod/core/observability_projections/source_provenance.rs`)**:
  - `accept_governed_decision_adoption` refuses non-owner self-acceptance, draft/rejected proposals, reasonless changes, edited proposals whose content digest disagrees with signed `DecisionConsentAttestation.proposal_digest` (`compute_decision_proposal_digest`), replayed predecessor/prior IDs (e.g., reusing `D1` as `D3`), and stale-predecessor races (`expected_predecessor_record_id` mismatch).
  - Unresolved competing branches (`record_competing_decision_branch`, `superseded_by_children`) are preserved order-independently without clock/arrival/text tie-breaking (`DECISION_TRACE_CONFLICT_UNRESOLVED`); `resolve_governing_decision_readonly` never emits a former or future-effective or retired rule as current (`former_rules_emitted_as_current = false`); and `archive_decision_payload_preserving_lineage` + `explain_decision_lineage_readonly` preserve permitted rationale chains while guaranteeing removed payloads are never recreated to satisfy audit (`payload_recreated_for_audit = false`).

## Host Marketplace, Governed Plugin Execution & Mid-Run Refund Security Boundaries (#2765, #2768, #2816, #2803)

- **Preserved `MARKET_ROOTS_UNPROVISIONED` negative control & out-of-repo verifier boundary (`src/decapod/core/extension_sdk.rs`, `src/decapod/core/marketplace.rs`)**: `marketplace::platform_pins()` remains `None` in the open-source binary (never embedding test keys); unprovisioned acquisition and execution fail closed with `MARKET_ROOTS_UNPROVISIONED`. Optional operator verifier files (`DECAPOD_MARKETPLACE_TRUST_ROOTS_FILE`) are rejected if located inside the repository, `.decapod/`, or `<project>.decapod` sidecar, or if release and grant Ed25519 keys collide or are zero (`MARKET_INVALID_PINS`).
- **Time-at-admission enforcement & single-flight locking (`src/decapod/core/marketplace.rs::install_internal`)**: Current wall time is re-sampled *after* download completes right before dual-root cryptographic admission, blocking grants that expire during slow transfers (`MARKET_GRANT_UNAVAILABLE`) while admitting valid post-start grants. Per-listing `fs2` locks prevent partial activation and duplicate transfers; staging artifacts stay non-executable (`0600`) and are always deleted on error or cancellation.
- **TOCTOU-proof exact-bytes launch, enforced isolation & pre-delivery hold/refund withholding (`src/decapod/core/marketplace.rs::run_plugin`, `#2816` Part 40)**: Verified executable and resource bytes are copied into a private `0700` ephemeral directory with mode `0500`/`0400` and re-hashed immediately prior to `Command::spawn`, guaranteeing `launched_bytes_sha256 == artifact_sha256` across concurrent updates and removals. Child processes run with `.env_clear()`, default-deny zero-egress proxy/env guards, bounded wall-time kills, bounded concurrent stdout/stderr caps, plaintext secret-canary scans, and rejection of `grants_readiness: true` or nested self-authorization/readiness fields. Before accepting output or writing a receipt, `run_plugin` re-checks session identity, local holds/revocations, and a fresh `post_exec` runtime grant — withholding results with zero receipt on mid-flight emergency security holds (`MARKET_RUN_HELD_MID_FLIGHT`) or refunds/revocations (`MARKET_RUN_REVOKED_MID_FLIGHT`) without impacting unrelated plugins.
- **Emergency security hold / quarantine & offline exposure disclosure (`src/decapod/core/marketplace.rs` Part 40–42)**: `LocalPolicyState` tracks `held_releases`, `held_digests`, and `hold_reasons` alongside `revoked_listings` and `revoked_digests`. Held or quarantined releases fail closed across `install`, `update`, `sync`, `restore`, `rollback` (`MARKET_ROLLBACK_TARGET_HELD` forbids rolling back to held bytes), and `run_plugin` on both clean and already-installed devices. `MarketplaceStatusReport` and `RunReceiptVerificationReport` emit `OfflineExposureDisclosure` (`instant_airgapped_recall_possible: false`, `online_grant_required_for_execution: true`) and `satisfies_other_runs: false`, explicitly disclosing air-gapped recall limits and ensuring prior completed receipts never satisfy interrupted runs.
- **Project-scoped legacy auto-routing isolation (`src/decapod/cli.rs::ProjectPluginsConfig::allows_auto_route`, `src/decapod/lib.rs`)**: Automatic legacy CLI/RPC routing dispatches to an installed Official Plugin ONLY when the repository explicitly lists that plugin in `.decapod/config.toml` `[plugins].enabled`; preserved `[plugins.pins]` and `[plugins.provider_overrides]` entries never activate auto-routing when a plugin is disabled (`enabled = []`), preventing disabled or globally installed binaries from silently hijacking repository commands.
- **Inert `SKILL.md` boundary & zero-authority offline verification (`src/decapod/core/plugin_sdk.rs`, `src/decapod/core/marketplace.rs`)**: `SKILL.md` preview and read-only RPC evaluation never execute markdown content, never touch network/accounts, reject local file links/scripts/undeclared resources/digest drift, and never emit `admitted_installed_release`. `verify_receipt_offline_in_store` operates strictly read-only with zero execution, zero network calls, and zero store mutation even after uninstall, logout, revocation/hold, and issuer shutdown.

## Fail-Fast Local Preflight Non-Authority (#2848) & Release CLI Parity / Workflow Digest Pinning Boundaries (#2849)

The release probe keeps the extracted executable and probe script mounted
read-only (#2910). Only the results directory accepts writes back to the
runner. Preserve the runner's UID and GID on those writes so cleanup
requires neither elevated host permissions nor a shared writable directory.

- **Local preflight can never grant publication readiness (`#2848`, `src/decapod/core/validation_runtime/local_preflight.rs`, `src/decapod/core/validation_runtime/snapshot.rs`)**: `local_preflight::check_remote_pre_push` returns `io::Result<Option<Blocker>>` strictly as a pre-push fail-fast gate. Passing local governance and `rustfmt` checks never creates a `VerifiedCheck`, never constructs an `ExecutionSelection`, and never sets `ready = true` or `publication_ready = true`; remote source-CI execution and authenticated artifact custody remain the sole authority for PR publication readiness. Failing local preflight aborts before `transport::accepted_target` and `transport::publish` so zero remote refs are pushed.
- **Fail-closed release CLI surface parity & exact workflow digest pinning (`#2849`, `assets/tools/verify_release_cli_parity.sh`, `src/decapod/core/readiness_profile.rs`)**: `verify_release_cli_parity.sh` extracts release archives into `umask 077` temporary directories with cleanup traps, probes binaries inside an isolated working directory without mutating repo state, and fails closed (`RELEASE_CLI_PARITY_FAILED`) on missing subcommands, version drift, malformed JSON, or capability omissions vs `--source-cli` / `--reference-binary`. `RELEASE_CLI_PARITY_WORKFLOW_DIGEST` is exact-SHA-256 and path-bound exclusively to `.github/workflows/release.yml` alongside `release-images.yml` without modifying `release-owner`, `release-publish`, or PR readiness obligations.

## Fail-Closed Prerequisite Verification, Custody & Tamper Boundaries (#2479, #2781)

- **No fabricated or cross-repository proof acceptance (`src/decapod/core/todo_state.rs`, `src/decapod/core/validation_history.rs`)**: Eliminates synthetic `"sha256:state-validated:..."` completion proofs and hardcoded `Some("verified")` projections on terminal receipts. Every verified completion and dependent readiness check binds candidate commit SHA, canonical validation record ID and digest, and canonical repository identity, rejecting cross-repository reuse, tampered duplicate validation events, bare migrated IDs, and revoked or superseded proofs fail-closed.
- **No detached-authority validation or silent remote-push drops (`src/decapod/core/todo_state.rs`, `src/decapod/core/sidecar_state.rs`)**: Validation binding capture and lease TTL extension require live authoritative exclusive lease custody (rejecting detached worktrees with `DETACHED_VALIDATION_AUTHORITY`), and `SidecarStateRepo::push_governance_stream` propagates remote push failures fail-closed (`SIDECAR_REMOTE_PUSH_FAILED`) while preserving idempotent retry for exact duplicate records after lost acknowledgements.
- **Sensitive command redaction & torn-read rejection (`src/decapod/core/work_claim.rs`, `src/decapod/core/todo.rs`, `src/decapod/core/todo_state.rs`)**: `VerificationDetails` caps recorded rows at 32 entries and strips raw command text; torn observations between task, lease, and prerequisite/governance refs fail closed with `WORK_CLAIM_OBSERVATION_CHANGED` rather than emitting mixed-epoch readiness.

## Layer B Dual-Root Contract-Transition Authority Wall (#2818), Bounded Snapshot Timeouts (#2817) & Verifier-Only Overlay Isolation (#2821)

- **Fail-closed default & anti-self-approval (`#2818`, `src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/repository_profile.rs`, `src/decapod/core/validation_runtime.rs`)**:
  - Without an independently authenticated contract-transition receipt, Layer B dual-root verification remains 100% unchanged and fails closed with `ACCEPTED_BASE_VERIFIER_FAILED` (`OverrideEligibility::NonOverridable`).
  - Only independently authenticated human authority bases (`ed25519_signed_receipt`, `github_pr_review`, `cloud_governance_decision`) are admitted; `validate_human_authorizing_principal` rejects agent-prefixed/bot/self identities and any principal matching `requesting_agent` or the active `DECAPOD_AGENT_ID` (`CONTRACT_TRANSITION_SELF_APPROVAL_DENIED`).
  - Trusted Ed25519 maintainer public keys are loaded strictly from `{accepted_base_sha}:.decapod/repository-policy-signers.json` (or machine-local `~/.config/decapod/maintainer-signers.json` outside CI), never from candidate commits or working trees; `sign_contract_transition_envelope` refuses private keys located inside the repository checkout or `.git` directory (`CONTRACT_TRANSITION_UNSAFE_KEY_PATH`).
  - Domain separation (`decapod.dual-root-contract-transition-approval.v1` vs Layer A `decapod.repository-policy-approval.v1`) prevents cross-layer replay: Layer B transitions can never remove/weaken Layer A required proof commands, can never retire `package.json`/`.decapod/*`/`.git/*`/workflows (`CONTRACT_TRANSITION_FORBIDDEN_PATH`), and never disable `overlay_package_json_scripts`.
  - Exact-tuple re-verification binds `accepted_base_sha` (`CONTRACT_TRANSITION_BASE_MISMATCH`), every retired replacement verifier's exact committed blob SHA-256 AND on-disk `O_NOFOLLOW` snapshot SHA-256 (`CONTRACT_TRANSITION_DIGEST_MISMATCH`), bounded `<= 86400s` TTL (`CONTRACT_TRANSITION_EXPIRED`), and revocation/replay blocking (`POLICY_APPROVAL_RECEIPT_REVOKED`). Unlisted modified verifier paths remain overlaid in Pass 1.
- **Strictly bounded Git materialization (`#2817`, `src/decapod/core/native_proof.rs`)**: Heavy Git object-materialization operations (`bundle create|unbundle|verify`, `archive`, `checkout`, `read-tree`, `hash-object`, `index-pack`, `pack-objects`, `unpack-objects`) remain hard-capped at `min(Budget::remaining(), 300s)` and lightweight metadata queries at `min(Budget::remaining(), 60s)`; no unbounded subprocess waits or unvalidated working-tree reads are permitted.
- **Verifier-scoped Pass 1 overlays (`#2821`, `src/decapod/core/repository_profile.rs`)**: Mixed package directories passed to generic suite runners overlay only verifier/test files (`*_test.go`, `testdata/*`, `*.test.*`, etc.) while keeping modified accepted-base test files and dedicated `tests/`/`scripts/`/`tools/` directories fully enforced.

## Remote knowledge revision (#2795)

Reject invalid names before connecting. Require exactly one matching ref with a positive generation and a non-null Git object ID. Never include raw provider responses, session material or updater metadata in the answer. An unavailable transport or missing cloud feature must fail without changing authority.

### Docker lifecycle build time (#2642)

A longer build allowance gives no permission to accept missing evidence. Interrupted jobs still fail closed, and all required custody records must belong to the current execution. The controller binds the new digest to its workflow path. Reject a different timeout or a replay under a different workflow path.

## First sidecar publication and completion reads (#2800)

Only a fresh observation of an empty control namespace and the same empty local root allow a create-only frontier update. A cached fetch, a failed fetch or a populated local history cannot establish that precondition. A competing first publication causes the losing writer to resynchronize before retrying.

## Sidecar task lease conflicts (#2799)

A blocked claim leaves the lease and resource refs unchanged. The observed agent ID and generation do not authorize a write, release or takeover. A resource conflict alone cannot establish who owns a task.

## Typed password scans in large files (#2814)

Typed binding checks cover every file extension. Only a runtime source established for the exact initializer may discharge a finding. Failure to evaluate an initializer remains a blocking finding.

## Git discovery during journal updates (#2805)

An explicit Git directory, common directory or worktree, a bare HEAD, a gitfile, or an uncertain filesystem result retains Git discovery. Canonical workspace host resolution runs first. The five-second governance lock deadline, journal lock and generation preconditions remain unchanged.

## Immutable Memoria Constitution Store Security & Isolation Boundaries (`src/decapod/core/constitution_memoria.rs`, #2767)

- **Strict outside-repo & outside-sidecar custody (`resolve_constitution_store_home`)**: Validates `$DECAPOD_CONSTITUTION_HOME` / `$HOME/.local/decapod/constitution` via `marketplace::validate_store_outside_repo_and_sidecar`, rejecting paths inside the source repository, `.decapod/`, or `<repo>.decapod` sidecars so multi-store local `u32` node IDs never collide or pollute governed project state.
- **Cryptographic, v2 tree, and data-only verification (`ReadOnlyConstitutionStore::open_pinned`)**: Verifies Ed25519 signature against trusted keys, semver schema compatibility (`CONSTITUTION_SCHEMA_INCOMPATIBLE`), exact commit OID and `tree_oid`, `ls-tree` path allowlist (`note-data/graph`, `note-data/<u32>`, `note-data/aux/<u32>.json`), 16..=256-byte Memoria v2 `Datagram::decode`, `AuxiliaryRecord::verify_integrity` (`body_sha256`), recomputed `content_digest_sha256`, and zero loose `.json`/`.md` files (`CONSTITUTION_STORE_LOOSE_FILE_REJECTED`). Rejects forbidden authority fields (`enforcement`, `claims`, `grants_readiness`, `authority_elevation`, `ambient_tools`) and stamps every resolved directive `data_only: true, grants_readiness: false`.
- **Anti-substitution, anti-downgrade & atomic staging (`stage_and_activate_corpus`, `admit_active_revision`)**: Verifies incoming corpora in `<parent>/.constitution-staging/<rev>-<nonce>` before atomic CAS ref promotion (`atomic_update_refs_local`), keeping the prior active revision intact on any failure or interruption. Rejects unauthorized silent downgrades (`CONSTITUTION_CORPUS_UNAUTHORIZED_ROLLBACK`), active ref tampering (`CONSTITUTION_STORE_REF_TAMPERED`), pin drift, and revoked releases (`CONSTITUTION_CORPUS_REVOKED`) fail-closed for current work while separating offline historical verification (`verify_historical_revision`, `admissible_for_current_work: false`).
- **Deterministic mandatory applicability (`resolve_mandatory_applicability`)**: Filters mandatory (`binding == "binding"` / `authority == "root-router"`) directives deterministically by exact scope/category match — never semantic ranking.

## Completion, proof and current custody (#2479, #2781, #2596)

A stale or unreadable custody or source check cannot authorize resumption of a prior proceed decision. `core/headless.rs` marks execution blocked in either case. A read leaves the journal intact. Explicit proof requests on the state backend fail before the archive write and lease retirement. The CLI cannot certify its own claim. Omitted prerequisite evidence cannot silently deserialize as ready.

## Immutable local container policy (#2785)

`plugins/container/policy_view.rs` binds the configured local branch inside the temporary Git view only when its host tip matches the captured accepted commit. A canonical local target with no matching local tip fails closed. The detached HEAD, limited policy objects and read-only mount remain in force. This grants no forge or publishing authority.

## Local Sidecar Sync Integrity, Finalized Rollback Fence, Offline Lease, Plugin Provenance, Delegation Ceiling & Observation Opt-Out Boundaries (#2773, #2770, #2772, #2775)

## Slim Local Kernel & Signed Constitution Provider Security Boundaries (#2766, #2767)

- **Compiled-binary-only Ed25519 Constitution provider admission (`src/decapod/core/constitution_provider.rs::verify_provider_admission`)**: Rejects loose markdown, JSON, YAML, TOML, script, and symlink provider paths fail-closed (`CONSTITUTION_PROVIDER_LOOSE_FILE_FORBIDDEN`), requires `verify_extension_manifest` conformance and valid Ed25519 signatures over compiled executable bytes against trusted publisher keys (`CONSTITUTION_PROVIDER_UNSIGNED_OR_INVALID`), and checks local revocation lists before every invocation (`CONSTITUTION_PROVIDER_REVOKED`).
- **Scrubbed-environment bounded execution & strict data-only guidance (`invoke_provider_rpc`, `validate_provider_document`)**: Launches admitted Constitution providers strictly with cleared/scrubbed environment variables (`env_clear()`), explicit timeout and stdout byte caps, and zero network or write authority (`grants_readiness = false`, `grants_authority = false`). Every returned node is schema-, scope-, size-, and reference-validated and rejected fail-closed (`CONSTITUTION_PROVIDER_DATA_ONLY_VIOLATION`) if it embeds executable instruction-override directives, forbidden authority claims, or non-data escape payloads.
- **No silent version substitution & scoped blocking (`resolve_provider_for_repo`)**: When `.decapod/config.toml` pins `[constitution].pinned_version` or `[constitution].pinned_content_sha256`, any version mismatch, digest drift, missing binary, or revocation fails closed with typed diagnostics (`CONSTITUTION_PROVIDER_PIN_MISMATCH`, `CONSTITUTION_PROVIDER_MISSING`, `CONSTITUTION_PROVIDER_REVOKED`) without silently substituting another installed version, while blocking only Constitution-dependent reads and leaving kernel-only governance, prompt safety (`core/agent_eval.rs`), worktree custody, and commit-bound validation unaffected.
- **Preserved kernel enforcement surface (`src/decapod/plugins/mod.rs`, `src/decapod/core/validate.rs`)**: Slimming never disables or weakens `core/agent_eval.rs` mandatory prompt safety, `policy`, `verify`, `container`, `memoria_bridge`, `knowledge`, `federation`, isolated worktree custody, commit-bound proof receipts, or independent historical replay (`core/decide_compat.rs`), and removes `tiktoken-rs` and unbacked optional capabilities from the default attack surface.

## Cloud Crate-Graph Inversion & Unified Memoria Cloud Security Boundaries (`#2725` Part 2)

- **Fail-closed authentication, session revocation & origin URI hygiene (`src/decapod/core/memoria_cloud.rs`, `src/decapod/core/cloud_client.rs`, `src/decapod/core/container_signer.rs`)**:
  - `validate_cloud_origin_uri` rejects empty, whitespace-containing, non-`http(s)`, and credential-bearing (`user:pass@host`) URIs fail-closed before constructing any `DactylCloudTransport`.
  - Unconfigured or unauthenticated `[repo].backend = "darkmatter"` / `"cloud"` projects fail closed (`CLOUD_PRINCIPAL_UNVERIFIED` / `OnboardingPending`) with zero silent upload and zero silent fallback to `.decapod/data/decapod.db` or sibling `<parent>/<project>.decapod`.
  - `DecapodCloudRpcTransport` maps HTTP 401/`PGRST301` authentication failures to `RestartRequired` via `cloud_client::record_rejected_credential_for_identity` and preserves 403 authorization denials without leaking raw server error text or bearer secrets; `container_signer` admits only explicit DPoP-bound `cloud-memoria-{write,read}` / `propodus_memoria_{write,read}_v1` operations.
- **Cryptographic integrity, authority-wall & cross-repo isolation (`src/decapod/core/memoria_cloud.rs`, `src/decapod/core/sidecar_state.rs`, `tests/darkmatter_memoria_cloud.rs`)**:
  - Every binary object and sealed archive chunk retrieved from Memoria Cloud is SHA-256 verified by `memoria-core` (`CloudObjectStoreBackend`); tampered payload bytes fail closed without being returned to callers.
  - 1-RTT indexed `RecordLookupQuery` enforces `DatagramPlane` separation (`AdvisoryMemory` vs `ControlPlane`) and strict `repository_scope` isolation so cross-repository reads/writes fail closed; 1 MiB archive write batching (`DecapodLabs/memoria#257`) bounds cloud commit payloads.
  - Dependency-graph inversion removes direct `dactyl-db` from `Cargo.toml` (`tests/release_dependency_policy.rs`), ensuring Decapod cannot bypass `memoria-core`'s storage/data-handler boundary to speak directly to provider endpoints. `src/decapod/core/gatekeeper/sql_context.rs` and `src/decapod/core/dactyl.rs` (`use ::memoria_core::data_handler::{...}`) verify trusted `memoria-core` crates.io dependencies and `memoria_core::data_handler::{Connection, Operation}` sinks while rejecting `memoria_core` shadowing and Cargo dependency substitutions fail-closed.

## Canonical `[repo] backend = "local"` Memoria Sidecar Custody, Non-Downgrade & Verified Retirement Boundaries (#2725, #2722)

- **Fail-closed sidecar-to-SQLite non-downgrade (`src/decapod/core/validate.rs::validate_project_config_toml`, `src/decapod/core/state_runtime.rs::effective_state_backend_for_project`)**: Once an accepted base uses the Memoria sidecar (`[repo] backend = "local"`/`"state"`/`"sidecar"` resolving to `StateBackendKind::Sidecar`), candidate branches attempting to downgrade to explicit `[repo] backend = "sqlite"` or `[state] backend = "sqlite"` fail closed with `BACKEND_POLICY_DOWNGRADE`. Compatible alias normalization (`"state"`/`"sidecar"` -> canonical `"local"` + `[state] backend = "sidecar"`) stays sidecar-backed and is never downgraded to SQLite.
- **Single-writer cutover lock, cold-interruption fence & SHA-256-verified backup retirement (`src/decapod/core/state_migrate.rs::MigrationWriterLock`, `assert_no_active_migration_for_mutation`, `migrate_sqlite_to_sidecar`, `retire_active_sqlite_db`, `rollback_migration`, `src/decapod/core/broker.rs`, `src/decapod/core/state_runtime.rs`)**: `decapod state migrate` and `decapod state rollback` acquire an exclusive OS lock (`.decapod/data/state-migrate.lock`) via `fs2::try_lock_exclusive()`. While `state-migrate.lock` or `migration_checkpoint.json` is present, both SQLite broker writes (`DbBroker::with_conn`) and runtime sidecar opens (`open_sidecar_for_project`) fail closed with `MIGRATION_IN_PROGRESS`, and `has_legacy_unmigrated_sqlite_db` prevents a partially seeded `<project>.decapod` from flipping active backend detection ahead of verified cutover. Before switching config, `migrate_sqlite_to_sidecar` re-verifies source `decapod.db` SHA-256 against `source_db_sha256` (`MIGRATION_SOURCE_DRIFT`), runs independent read-back verification (`verify_migration`), writes `migration_receipt.json`, atomically updates `.decapod/config.toml` to `[repo] backend = "local"` + `[state] backend = "sidecar"`, re-checks the frozen pre-v1 backup SHA-256, retires active `decapod.db` (plus `-wal`/`-shm`), and only then removes `migration_checkpoint.json`. `decapod state rollback` recovers cleanly from both completed and cold-interrupted migrations while preserving `<project>.decapod`.
- **Physical-sidecar `NC8` knowledge promotion enforcement & broker mutation policy (`src/decapod/core/validate.rs::validate_knowledge_promotions_if_present`, `src/decapod/plugins/policy.rs::enforce_broker_mutation_policy`, `src/decapod/core/todo_state.rs::archive_task_state`, `src/decapod/core/state_runtime.rs::find_bounded_decapod_project_root`)**: `validate_knowledge_promotions_if_present` dispatches on physical sidecar mode (`state_runtime::is_state_project`) rather than literal `backend == "state"`, inspecting `sidecar.list_control_records("knowledge", 10_000)` and enforcing `approved_by != actor` (`PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED`) uniformly across Memoria sidecar (`local`/`state`/`sidecar`) and SQLite. Sidecar mutations (`todo.archive` and brokered operations) enforce broker mutation policy parity without opening `decapod.db`, and project root discovery stops at `.git` boundaries and requires `.decapod/config.toml` so stray ancestor `.decapod/` directories cannot hijack repository backend resolution.

## Regression Scenario Redaction, Holdout Isolation & Non-Authorizing Advisory Grader Boundaries (#2696)

- **Zero-egress redaction & private-material exclusion (`src/decapod/plugins/eval.rs::propose_regression_scenario_fixture`, `check_redacted_scenario_text`)**: Every text field in a scenario fixture proposal is rejected fail-closed if it contains raw conversation transcripts (`<|im_start|>`, `User:`/`Assistant:` logs), hidden reasoning markers (`<thinking>`, `reasoning_content`), credentials/secrets (`trace::redact_string`, `db_maintenance::redact_secrets`, `trust_egress::scan_for_credential_leaks`), private source markers, or >12-line copied source dumps, and total serialized size is capped at `64 KiB`. Proposals are strictly `proposal_only = true`, `auto_applied = false`, `grants_readiness = false`, and `grants_authority = false`.
- **Frozen holdout isolation & anti-self-serving check enforcement (`inspect_fixture_test_weakness`, `proposal_to_required_eval_cases`, `verify_regression_fixture_proof`)**: Holdout cases require an immutable `holdout_frozen_digest` independent of repair and `independent_criterion = true`; mutating or dropping a frozen holdout fails closed with `EVAL_HOLDOUT_ISOLATION_VIOLATION`. Checks depending on agent self-report/notes or lacking independently observable effects are blocked from admission (`EVAL_FIXTURE_WEAKNESS_BLOCKED`).
- **Model grader non-authority & exact-subject invalidation**: Advisory model judgments (`AdvisoryModelJudgment`, `AdvisoryGraderSensitivitySummary`) unconditionally carry `advisory_only = true`, `grants_independent_proof = false`, and `authorizes_promotion = false`, can never override a failed deterministic criterion or mint missing deterministic proof, and cannot substitute for exact `(repo, revision, subject_digest, input, test, policy, compiler)` binding. Typed evidence fed into `causal_graph::ingest_external_observation` remains bound by `CHECK(grants_readiness = 0)`.
- **Failure-family redaction, non-authority & anti-spoofing boundaries (`group_failure_families`, `verify_failure_family_index`)**: All failure observation and classification-correction text fields pass `check_redacted_scenario_text`, rejecting raw transcripts, hidden reasoning, unredacted secrets/credentials, and private source blocks fail-closed. `FailureFamilyIndex` enforces `common_root_cause_asserted = false`, `grants_readiness = false`, `grants_authority = false`, `closes_earlier_obligations = false`, and `raw_transcripts_collected = false`; Memoria recalled items remain explicitly `advisory_only = true`, self-reported repairs (`verified_independently = false`) and later unrelated successful calls are refused from closing earlier obligations, and tampered family indices fail closed with `EVAL_FAILURE_FAMILY_AUTHORITY_VIOLATION` or `EVAL_FAILURE_FAMILY_TAMPERED`.

## Integrity-Verified Consumer CI Binary Installation & Stale-Shadow Rejection (#2675)

- **SHA-256-verified exact-version CI bootstrap (`src/decapod/core/assets.rs::template_github_action`, `tests/init_ci_scaffolding.rs`)**: Consumer `.github/workflows/decapod-validate.yml` resolves the exact `<!-- decapod-release: X.Y.Z -->` pin from `AGENTS.md`, downloads the matching GitHub Release tarball and `.sha256` sidecar over HTTPS (`--proto '=https' --tlsv1.2`), enforces `sha256sum --check --status` before extraction, isolates cached binaries strictly by exact semver, and verifies `decapod system version` equals the declared pin before invoking `decapod validate` (eliminating unpinned `cargo binstall` installs and `hashFiles('AGENTS.md')` cache poisoning).
- **Shadowed-controller and partial-release refusal (`assets/tools/verify_release_convergence.py`, `tests/release_dependency_policy.rs`)**: Rejects stale shadowed `decapod` executables on `PATH` (`STALE_SHADOWED_BINARY`), mismatched `AGENTS.md` controller versions (`INCOMPATIBLE_CONTROLLER_CONTRACT`), Homebrew/GitHub checksum divergence (`HOMEBREW_CHECKSUM_MISMATCH`), and native-only partial releases (`PARTIAL_RELEASE_NOT_CONVERGED`).

## Live Delegated Task Ceilings & Zero-Authority Disclosure Metadata Boundaries (#2578, #2145)

- **Fail-closed live delegation ceiling enforcement (`src/decapod/core/action_admission.rs::derive_kernel_boundary_policy`, `admit_action`, `src/decapod/core/effective_grant.rs::resolve_live_delegation_ceiling_for_task`, `#2578`)**:
  - Authoritative kernel action admission derives `BoundaryPolicy.delegation_ceiling` directly from canonical `decapod.db` task lineage, `events::TODO` (`task.delegation.policy`) records, and accepted repository policy rather than leaving `delegation_ceiling: None`.
  - Delegated child tasks remain strict subsets of both accepted policy and parent delegation ceilings across action classes, allowed/denied write subpaths (including empty-intersection fail-closed removal of `WorkspaceWrite`), and allowed egress hosts.
  - Broken or cyclic parent lineage, ambiguous or malformed scopes, candidate policy widening, inactive/revoked/expired parent leases, parent actor or `lease_generation` rotation after delegation, stale `policy_revision`, exhausted delegation depth, recipient mismatches, and expired delegation timestamps all fail closed with `AdmissionCauseCode::DelegationWideningDenied`, while ordinary non-delegated root tasks retain unchanged behavior.
- **Knowledge, recall, and disclosure metadata non-authority invariant (`src/decapod/core/action_admission.rs`, `tests/action_admission_2031.rs`, `#2145`)**:
  - Allowed knowledge, recall, and disclosure metadata carried in `ActionAdmissionRequest.provenance_labels`, `argument_metadata`, or `stated_purpose` is strictly informational and never confers Decapod action authority, custody, protected-path override, verification/completion proof (`is_completion_proof = false`), or remote publication authority.

## Live `[repo] backend = "state"` Custody, Non-Downgrade & Zero-SQLite Isolation Boundaries (#2647, #2649, #2650, #2652, #2660)

- **Strict Plane 4 host-local isolation (`src/decapod/core/witness_store.rs`, `src/decapod/core/authoring.rs`, `src/decapod/core/action_admission.rs`)**: In `state` mode, `HostWitnessStore::open_for_store` always calls `HostWitnessStore::open_isolated(&store_root.join("witnesses.db"))` so legacy `decapod.db::request_dedupe` is never opened as a fallback. Worktree authoring bindings (`WitnessKind::AuthoringBinding`) remain strictly host-local and are never pushed into `<repo>.decapod` Git refs; retiring, yielding, handing off, completing, or archiving a task atomically deletes its host-local binding.
- **Monotonic lease generation fencing (`src/decapod/core/sidecar_state.rs::release_lease`)**: Releasing an exclusive lease atomically commits `frontier.tasks[task_id].lease_generation` in the same multi-ref CAS transaction as deleting `refs/decapod/leases/<task-id>` and resource locks, preventing generation rollback (`1 -> 2` strictly monotonic across release/re-claim) and fencing stale lease holders.
- **Fail-closed candidate non-downgrade & SQLite refusal (`src/decapod/core/validate.rs`, `src/decapod/core/db_maintenance.rs`, `src/decapod/core/todo_state.rs`)**: `validate_project_config_toml` blocks candidate branches from downgrading accepted `[repo] backend = "state"` to `"local"` (`BACKEND_POLICY_DOWNGRADE`), `validate_repo_store_dogfood` rejects unreconciled offline provisional leases (`PROVISIONAL_LEASE_UNRECONCILED`), `db_maintenance` rejects local SQLite maintenance capabilities (`STATE_LOCAL_SQLITE_UNSUPPORTED`), and `knowledge::record_promotion_event` enforces `approved_by != actor` (`PROMOTION_SEPARATE_AUTHORIZATION_REQUIRED`) before appending `DatagramPlane::ControlPlane` records to `refs/decapod/governance/knowledge`.

## Local container validation without database backup (#2592, #2641)

The accepted policy view excludes host remotes, hooks, unrelated blobs and history. Its local branch and remote-tracking names both point to the captured commit. HEAD stays detached. A later host branch update cannot alter either isolated name and invalidates a new admission against the old target (#2785). The runner rejects stale authority and conflicting policy proposals. A candidate cannot grant backup to itself. The existing local runner shares coordination data, so use a trusted image and command.

## Four-Plane `[repo] backend = "state"` Custody, Broker Write-Guard & `changelog_reader` Egress Boundaries (#2648, #2650, #2652, #2660)

- **Plane 4 host-local witness isolation (`src/decapod/core/witness_store.rs`, `src/decapod/core/action_admission.rs`, `#2648`)**: All 8 security-critical custody artifacts (`AdmissionNonce`, `AdmissionDecision`, `AdmissionDenial`, `ExecutionClaim`, `ExecutionWitness`, `ReconcileReceipt`, `WorktreeFlowTaint`, `TaskFlowTaint`) are persisted in host-local `<data_root>/witnesses.db` and never written into the `<repo>.decapod` Git sidecar or committed to product history; `action_admission.rs` reads Plane 4 first so pruning `request_dedupe` cannot destroy active replay guards or execution witnesses.
- **Fail-closed storage format compatibility & policy guard (`src/decapod/core/broker.rs`, `src/decapod/plugins/policy.rs`, `#2648`)**: Suppressing default `events(stream='broker')` writes on read-only and `*.init` schema-ensure paths preserves `check_storage_format_compatibility(conn)?` strictly before any DDL runs in `is_schema_init` (guaranteeing zero on-disk mutation against incompatible `min_writer_version` stores), while `zone_policy_from_todo` checks `sqlite_master` for `risk_zones` consistently with `enforce_broker_mutation_policy_on_conn`.
- **Private-only sidecar & cloud credential separation (`src/decapod/core/backend.rs`, `src/decapod/core/state_backend.rs`, `src/decapod/core/dactyl.rs`, `src/decapod/core/sidecar_state.rs`)**: `[repo] backend = "state"` rejects cloud URI/bearer credentials fail-closed (`StorageContext::resolve`, `dactyl.rs`), forbids nesting `<repo>.decapod` inside the product repository, enforces `private_only = true` remote provisioning and `receive.fsckObjects = true` / `receive.unpackLimit = 1` on local bare remotes.
- **Inventoried `changelog_reader` egress & non-authorizing version check (`src/decapod/lib.rs`, `src/decapod/core/assets.rs`, `src/decapod/core/docs_cli.rs`, `docs/trust-and-egress-inventory.md`)**: `decapod docs changelog --check-update` keeps `docs_cli.rs` free of outbound sinks, reuses the inventoried `crates_version_check` HTTPS sink in `lib.rs` with offline-safe fallback, and preserves the mandatory `"never authorizes a toolchain change"` invariant in all generated agent entrypoints.

## Recovery after interruption and policy changes

`CanonicalEvidenceStore::read_range` in `src/decapod/core/evidence_recovery.rs` checks the policy version at ingestion as well as the active access grant. Even a newly issued grant cannot disclose bytes processed under a previous policy. Regenerate the evidence under current policy before requesting a range.

## Measured tool lookup in shared installations (#2645)

Reject conflicting shadows of measured names in either order. Recheck the source mapping and declared symlinks, measure tool bytes and reject persistent changes to scratch links. This limits ordinary PATH lookup only. It grants no sandbox guarantee, new tool authority or permission to edit owner guidance.

## Host-Toolchain Path Refresh Anti-Substitution & Non-Weakening Boundaries (#2633)

- **Fail-closed refresh invariants (`src/decapod/core/repository_profile.rs::host_toolchain_file_refresh_allowed`, `host_toolchain_environment_refresh_allowed`, `trusted_toolchain_install_family_with_extra`)**:
  - Autonomous refresh is refused (requiring `POLICY_TRANSITION_DECISION_REQUIRED`) whenever the accepted `program` or `toolchain_files` entry still exists on disk, whenever the executable basename changes (e.g. `node` -> `true`/`sh`), whenever `args`, `directory`, `timeout_seconds`, non-`PATH` environment, or required checks are altered or weakened, whenever a `PATH` directory count changes, or whenever a non-host platform entry is edited.
  - Candidate paths pointing inside the source checkout, using relative or `..`/`.` traversal components, resolving to non-regular files, leaving the trusted system/package-manager prefix allowlist (such as `/tmp` or user home directories), or crossing package families (e.g. `homebrew-arm64:node` -> `homebrew-arm64:python`) fail closed.

## Freehand Executable Governance Security, Anti-Spoofing & Revocation Boundaries (#2612, #2613, #2614, #2615, #2591)

- **Executable safety backing & out-of-scope rejection (`src/decapod/core/instruction_surface.rs`, `#2612`)**: `InstructionInventory::validate` fails closed (`SAFETY_REMOVAL_UNBACKED`) if any `EnforceableConstraint` lacks an executable `enforcing_check`. `evaluate_approach_against_release_rules` rejects out-of-scope file mutations (`OUT_OF_SCOPE_EFFECT:<path>`), unverified completion claims (`UNVERIFIED_COMPLETION`), and isolation/custody/egress violations uniformly across all agent approaches.
- **Non-renewing waits & immediate privilege revocation (`src/decapod/core/governed_wait.rs`, `#2613`)**: Waiting and reconnecting set `authority_renewed = false` and never extend `lease_expires_at_unix_ms`. Cancellation, custody expiry (`CUSTODY_EXPIRED`), deadline expiry, and revision supersession (`STALE_REVISION_SUPERSEDED`) immediately set `privileges_revoked = true`; late results arriving afterward set `late_result_received = true` and cannot resurrect jobs or authorize publication.
- **Per-read access/freshness rechecks & transcript tampering immunity (`src/decapod/core/evidence_recovery.rs`, `#2614`)**: Every `CanonicalEvidenceStore::read_range` call independently rechecks grant revocation (`ACCESS_REVOKED`), scope, active policy version (`POLICY_CHANGED`), and revision freshness (`STALE_REFERENCE`) while preserving `core::trace::redact_string` secret redaction. `verify_against_working_transcript` ensures rewritten conversation transcripts claiming `"status":"verified"` or `"authority":"granted"` never alter canonical authority or verification status.
- **Conservative clock-skew & agent-reading anti-spoofing (`src/decapod/core/runtime_budget.rs`, `#2615`, `#2591`)**: Backward or skewed wall clocks set `clock_skew_detected = true` and compute conservative minimum remaining deadline and lease margin. `enforce_budget_limit` rejects agent-supplied budget readings attempting to expand enforced limits (`agent_override_rejected = true`) and keeps `publication_authorized = false` unconditionally. In `#2591`, reserved production promotion decisions lacking human authorization fail closed and are accounted separately from routine operations.

## Recovery Checkpoint Container Confinement and Pushed-Work Anti-Duplicate Security Boundaries (#2611, #2616)

- **Fail-closed container allowlist and mount confinement (`src/decapod/core/container_custody_proof.rs::evaluate_recovery_checkpoint_container_coverage`, `#2611`)**: Admitting partial coverage for absent optional allowlisted containers never weakens security boundaries. Any running container absent from `allowlisted_containers` (`UNALLOWLISTED_CONTAINER_RUNNING`), any bind mount outside canonical `allowed_bind_mount_roots` or using sibling-prefix spoofing, relative paths, or `..` parent traversal (`CONTAINER_MOUNT_UNCONFINED`), any missing required bind mount (`CONTAINER_MOUNT_MISSING`), any missing explicitly required container (`REQUIRED_CONTAINERS_NOT_FOUND`), any empty allowlist (`CONTAINER_ALLOWLIST_EMPTY`), or zero verified running allowlisted containers (`NO_RUNNING_ALLOWLISTED_CONTAINERS`) fails closed (`RecoveryCheckpointContainerCoverageVerdict::FailedClosed`, `checkpoint_admitted = false`).
- **Non-destructive pushed-work recovery, anti-bypass, and custody preservation (`src/decapod/core/pushed_work_recovery.rs`, `#2616`)**: Push banners never establish readiness (`readiness_inferred_from_push_banner = false`). Exact substantive-content equivalence across differing bases or governance artifacts never authorizes merging, closing PRs, or deleting branches (`authorizes_branch_deletion = false`, `authorizes_pr_close = false`, `authorizes_auto_merge = false`). Active foreign task leases block takeover fail-closed (`ACTIVE_OWNER_CONFLICT`), signed history is preserved (`preserves_signed_history = true`), stale head/base validations and live head/base movements block publication immediately before forge mutation, and already-merged PRs require verified `merge_commit_sha` post-merge verification without republishing duplicates.

## Symlink-Safe Toolchain Verification, Anti-Retargeting Seals, and Anti-Shadowing Boundaries (#2597, #2598)

- **Checkout-escape & regular-file enforcement (`src/decapod/core/validation_runtime/repository_host.rs::installed_file`, `declared_path`)**: Symlinks in declared `program`, `toolchain_files`, and `PATH` entries are resolved via `fs::canonicalize` and rejected fail-closed whenever either the declared path or resolved canonical target lies inside `root` or `canonical_root` (`reason=inside_checkout`), dangles (`reason=symlink_target_missing`), or resolves to a non-regular file (`reason=not_regular_file`).
- **TOCTOU link-retargeting & version-change detection (`AuthorizedRepositoryProof::verify`)**: Canonical executable and `PATH` directory paths are frozen into `Invocation`, and every observed symlink-to-canonical mapping is pinned in `AuthorizedRepositoryProof.verified_symlinks` and re-verified before and after `execute_native`. Retargeting a symlink between selection and launch fails closed with `REPOSITORY_PROOF_SEAL_MISMATCH`, while upgrading a binary behind a stable symlink alters both `invocation_digest` and `toolchain_digest`.
- **Anti-shadowing & unmeasured-executable exclusion (`declared_path`)**: Empty `PATH` segments (`reason=empty_path_entry`), executables outside the reviewed `installed` closure (`reason=unmeasured_executable`), and distinct canonical executables sharing the same basename across `PATH` directories (`reason=ambiguous_shadowed_executable`) fail closed, while benign directory aliases (e.g. Linux `/bin -> /usr/bin`) deduplicate to one canonical directory.
- **Tracked-tree signal integrity (`src/decapod/core/project_specs.rs::git_tracked_significant_paths`, `repo_signal_fingerprint_with_io`)**: Verifies `git rev-parse --show-toplevel` canonically matches `project_root` before reading `git ls-files -z --cached --others --exclude-standard`, excluding `.gitignore`d noise and worktree `.git` variance while binding unignored source edits and preserving `BoundedEpochInput` `O_NOFOLLOW` and byte/file limits during bounded epoch capture.

## Per-Commit Provenance Qualification and Zero-Elevation Signed Observation Boundaries (#2477, #2606)

- **No inherited provenance inflation or bare-status receipt spoofing (`src/decapod/core/observability_projections/source_provenance.rs`, `src/decapod/core/governance_document/checkpoint_history.rs`, `#2477`)**: A child commit that edits a material file without updating `.decapod/governance.json` or attaching a valid `Decapod-Checkpoint:` trailer bound to its parent never inherits the parent's executor, custody holder, task, run, or checkpoint as explicit attribution for the child edit. Bare status strings (`{"status": "passed"}`) never satisfy typed `ValidationReceipt` integrity (`historical_proof_receipt_present = false`, `historical_proof_passed = None`), malformed receipt digests fail closed (`historical_proof_passed = Some(false)`), ancestor receipts disclose their evaluated `git_revision` explicitly, and `grants_current_readiness` remains `false` in every case. Shallow/grafted repositories and histories diverged from a caller-supplied trusted commit fail closed as `inaccessible` / `diverged_from_trusted` rather than fabricating continuity.
- **Zero-elevation portable signed observation boundaries (`src/decapod/core/interop/portable_observation.rs`, `src/decapod/core/interop/native_boundary.rs`, `#2606`)**: Imported signed observations expose `signature_status`, `configured_trust`, `subject_applicability`, `witness_independence`, and `local_validation` separately and enforce `PortableObservationAuthorityLimits::zero_elevation()` (`grants_validation_credit = false`, `grants_readiness = false`, `grants_custody = false`, `grants_publication_authority = false`, `grants_merge_authority = false`, `admits_effects = false`, `turns_text_into_policy_or_commands = false`, `available_for_proof = false`). Oversized (`> 64 KiB`), malformed, unsupported-version, and secret-bearing payloads are rejected before persistence; valid signed reports of failed checks remain `failed`; and readiness, custody, publication, and merge decisions remain identical before and after every import.

## Pre-Commit Evidence Applicability, Custody, and Profile Non-Conflation Boundaries (#2526)

- **No stale or staged-split completion bypass (`src/decapod/core/completion_evidence.rs`, `src/decapod/core/observability_projections/validation_plan.rs`)**: Pre-commit edits, staged-vs-unstaged (`MM`) Git index splits, tampered false-success receipts (`FORGED_VALIDATION_RECEIPT`), failed or zero-assertion checks (`VALIDATION_RECEIPT_FAILED`, `ZERO_ASSERTION_SUITE`), partial observations (`incomplete`), changed check requirements (`altered`), and drifted test dependencies or evaluation oracles all fail closed while preserving immutable historical evidence separately from current applicability.
- **Single-use custody, replay, and profile integrity (`src/decapod/core/action_admission.rs`, `tests/working_state_evidence_applicability_2526.rs`)**: Replayed nonces, duplicate reconciliations, foreign-session reconciliation attempts, late previous-attempt generations, revoked or expired custody, and post-admission target scope drift fail closed (`StaleOrExpiredCustody` / `PostAdmissionMutation`), and cooperative host hook profiles (`CooperativeOnly`, `governed_ready = false`) never claim independently mediated enforcement (`ObservedHostMediated`, `GovernedVerified`).

## Strict First-Party Request Proof Non-Downgrade & Enrollment Custody Boundaries (#2499)

- **No silent downgrade of first-party strict request proof (`src/decapod/core/cloud_client.rs`)**: `resolve_operational_session` refuses `DECAPOD_CLOUD_AUTH_SCHEME=bearer` fallback whenever `connector.requires_request_proof()` is true and treats `connector.requires_request_proof()` as strict DPoP so `https://api.decapodlabs.ai` sessions never silently drop to bearer-only transport.
- **No stranded unenrolled private keys in `DeviceKeyStore`**: Pre-enrollment strict-proof human-bearer calls (`AccountOperation::Status`, `AccountOperation::DeviceChallenge`, `AccountOperation::DeviceStepUp`, and keyless `AccountOperation::DeviceRevoke`) use an ephemeral in-memory Ed25519 key when no enrolled key exists and never write an unenrolled private key to disk; `enroll_device_raw` persists a newly generated key via `DeviceKeyStore::save` only after `AccountOperation::DeviceEnroll` succeeds.
- **Session preservation on local preflight failure**: Mapping `device_proof_required` to `CloudAuthStatus::KeyLost` (`dpop_proof_required`) ensures local signer preflight diagnostics do not destroy an otherwise valid saved human session while still failing closed before network dispatch.

## Fail-Closed Cloud Resource Contention Redaction & Non-Fallback Invariants (#2067)

- **Zero local fallback & zero arbitrary remote detail leakage (`src/decapod/core/error.rs::CloudResourceContentionDiagnostic`, `src/decapod/core/dactyl_todo.rs::classify_cloud_claim_mutation_error`)**: Hosted Cloud shared-resource claim refusals construct fixed-template diagnostics containing only canonical task/resource/holder identifiers and never echo arbitrary remote database or HTTP error text. Refused claims grant zero authority (`authority_granted = false`), never create `.decapod/data/decapod.db` (`local_fallback = false`), submit zero write batches on preflight occupancy or malformed scope, and submit at most one write batch on a commit-time race.
- **No conflation of unknown mutation outcomes or auth failures (`classify_cloud_claim_mutation_error`)**: `Authentication`, `Authorization`, `Unavailable`, `Timeout`, `Transport`, `RateLimited`, `Quota`, `Protocol`, and `Corrupt` errors never classify as `resource_occupied` and never trigger automatic replay.

## Harness Discovery Trust, Conflict-Safe Config & Anti-Stale Host-Switch Boundaries (#875)

- **No arbitrary skill auto-trust, no config overwrite, and separate enforcement reporting (`src/decapod/core/harness_packaging.rs`)**:
  - Every `HarnessIntegrationRow` pins `automatic_arbitrary_skill_trust = false` (`#672`), `vendor_prebundled = false` unless backed by shipped artifacts, and explicit `known_bypass_paths`, never conflating cooperative hooks or tool discovery with OS/forge enforcement.
  - `install_or_update_harness_manifest` and `remove_harness_manifest` mutate exclusively `mcpServers.decapod` via atomic temp-file rename, preserve all user-authored keys and sibling MCP servers, and fail closed with `HARNESS_CONFIG_CONFLICT` on non-object or corrupt host configuration files without touching disk.
  - `evaluate_harness_switch` rejects stale intent revisions (`StaleIntentRevision`), regressed custody generations (`StaleCustodyGeneration`), dropped pending obligations (`PendingObligationDropped`), and dropped proof references (`ProofReferenceDropped`) fail-closed across host transitions.

## Source-Merge Full GitHub Actions Gate Anti-Premature-Merge Boundaries (#2248)

A batch digest cannot authenticate its inputs. The observer must verify each
review against its signed head and check the current custody generation before
supplying evidence. The trusted provider must bind that evidence to the
expected base, candidate and tested tree in one guarded transition. A forge
without these guarantees stays on serial admission (#2638).

- **No premature source merge ahead of full Actions verdict (`src/decapod/core/source_merge_verdict.rs`)**:
  - Rejects ordinary and manual source merges when any applicable GitHub Actions check (including `Tests (integration)`) is queued, unassigned, in-progress, missing, failed, cancelled, or skipped (`UnassignedOrQueuedRequiredJob`, `MissingRequiredActionsJob`, `FailedOrCancelledRequiredJob`, `SkippedRequiredSourceJob`), even if all `push` workflows and a narrow subset of branch rules passed.
  - Rejects unrelated check providers (`provider_app_id != 15368`, `UnrelatedCheckProviderRejected`), stale head/base observations (`HeadOrBaseShaMismatch`), missing PR workflow completion timestamps (`IncompletePullRequestWorkflow`, `MissingWorkflowCompletionTimestamp`), and branch-rule gaps omitting full-gate source checks (`BranchRuleGapBeforeFullVerdict`).

### Source merge evidence and enforcement (#2248, #2916)

The shadow evaluator in `src/decapod/core/source_merge_verdict.rs` can reject
evidence. The forge enforces the active repository rules on manual merges.
The staged verdict reads Actions, contents and pull request data without
checking out repository files or calling project scripts. Missing PR
associations and incomplete run lists block the verdict. The job has no
authority to approve or merge.

## Governed Local-to-Cloud Cutover State Convergence & Non-Fabrication Invariants (#2176)

- **No silent migration & fail-closed authorization (`src/decapod/core/cloud_cutover_convergence.rs::validate_cutover_authorization`, `execute_authorized_local_to_cloud_replay`)**: Local-to-Cloud history replay requires an explicit, active, non-revoked, non-expired `CutoverTransitionAuthorization` pinned to exact 40-hex `source_commit`, 64-hex `source_db_sha256`, canonical `owner/repo`, and `Local -> Cloud` direction. Missing, revoked, expired, or wrong-direction authorizations fail closed with `CutoverDisposition::TransitionUnauthorized` before reading or mutating any target state.
- **Historical SQLite byte immutability & zero fabrication (`extract_recoverable_local_history_readonly`, `file_sha256_hex`)**: Historical `.decapod/data/decapod.db` paths reject symlinks (`CUTOVER_SOURCE_DB_SYMLINK_REJECTED`), open strictly via `DactylBridge::open_local(..., AccessMode::ReadOnly)`, and assert before-and-after SHA-256 byte identity (`source_db_preserved == true`). Snapshot hash drift (`CUTOVER_SOURCE_DB_DIGEST_MISMATCH`), corrupt SQLite files, missing canonical tables, foreign repository records (`CUTOVER_FOREIGN_REPOSITORY_RECORD`), and unsupported event streams (`CUTOVER_UNSUPPORTED_EVENT_STREAM`) fail closed with `CutoverDisposition::UnsupportedHistory` rather than silently dropping or fabricating state.
- **Ordinary Local isolation & distinct unavailable-backend retryability (`probe_explicit_backend_selection`, `BackendSelection::route`)**: Ordinary Local repositories remain strictly Local across worktrees and clones and continue rejecting remote datastore URIs fail-closed. Unavailable or mid-replay interrupted Cloud targets return `CutoverDisposition::BackendUnavailable` (`retryable = true`), never claim `CutoverConverged`, leave historical SQLite bytes untouched, and converge cleanly without duplicates upon idempotent retry.

## Protected Remote Delivery Anti-Bypass & Four-Question Publication Boundaries (#2044)

- **Non-agent-editable remote protection & trusted producer enforcement (`src/decapod/core/protected_remote_delivery.rs`)**:
  - Refuses to treat agent-editable rulesets (`ProfileUnenforceableOrAgentEditable`), advisory comments/README checklists/local git hooks (`AdvisoryOrLocalHookNotRemoteEnforcement`), untrusted/spoofed contributor status checks (`UntrustedOrSpoofedCheckProducer`), missing observed execution (`ObservedExecutionMissing`), direct pushes (`DirectPushToProtectedTargetBlocked`), or unmediated Git operations (`UnmediatedGitBypassNotGovernedCompletion`) as governed protected-target completion.
  - Enforces exact `(current_head_sha, current_base_sha, accepted_policy_digest)` applicability (`HeadShaDrifted`, `BaseShaDrifted`, `AcceptedPolicyDigestDrifted`), rejects unaccepted candidate test-plan edits (`CandidateTestPlanUnaccepted`), and binds publication to current four-question epochs (`FourQuestionEpochDrift`) plus required mediated-effect witnesses (`MediatedEffectEvidenceMissingOrStale`) so green source checks alone never authorize completion when mediated effect custody is missing or stale.
  - Explicitly qualifies external override/bypass boundaries (repository admins, compromised forge credentials, disabled rulesets, unprotected scratch refs) instead of claiming universal unbypassability.

## Zero-Setup Cloud Contributor Scope Isolation, Anti-Tamper Resumption & Zero-SQLite Boundaries (#1896)

- **Fail-closed authorization & zero local SQLite fallback (`src/decapod/core/cloud_zero_setup_onboarding.rs`)**:
  - Local-backend repositories short-circuit with `LocalBackendNoCloudEgress` and `network_egress_performed = false`.
  - Cloud-backend repositories verify exact normalized `owner/repo` scope (`RepositoryScopeMismatch`), active server-issued per-repository GitHub handle authorization (`ContributorUnauthorizedForRepository`), revocation lists (`ContributorRevoked`), session expiry (`SessionExpiredOrRevoked`), and purchased seat capacity (`PurchasedSeatCapacityExhausted`), always preserving `local_sqlite_created = false`.
  - `resume_after_minimal_github_signin` verifies exact `(operation_id, original_prompt_digest)` parity (`PendingOperationMismatch`) so post-signin resumption cannot substitute a different request.

## Multi-Org Cloud Tenant Isolation & Zero-SQLite Outage Continuity Boundaries (#1895)

- **Fail-closed tenant isolation and convergence guards (`src/decapod/core/cloud_tenancy_parity.rs`)**:
  - Rejects shared database namespaces across organizations (`SharedDatabaseNamespaceAcrossOrgs`), cross-org entity ID leakage (`CrossOrganizationLeakDetected`), silent Local SQLite fallback during steady-state or outage (`SilentLocalSqliteFallbackDetected`), single-page or truncated readback (`MultiPageReadbackNotExercised`, `PartialOrUnsupportedHistoryIncomplete`), revision/sequence/relationship divergence across independent clients, lost or duplicate acknowledged effects, repository identity drift, lost claims, and unreconciled unknown outcomes.

## Cloud E2E Zero-SQLite, HTTPS Origin & Anti-Fabrication Boundaries (#2037)

- **Fail-closed zero-SQLite and live-credential honesty (`src/decapod/core/cloud_e2e_smoke.rs`)**:
  - `scan_forbidden_local_sqlite_files` detects any `.db`, `.db-wal`, `.db-shm`, `.sqlite`, or `.sqlite3` artifact created inside `.decapod/` (excluding sibling `workspaces/`) and `evaluate_cloud_e2e_smoke` fails closed (`LocalSqliteArtifactCreated`) whenever a leak occurs.
  - Rejects non-HTTPS or credential-bearing Cloud API origins (`InsecureOrInvalidCloudOrigin`), raw JSON handoff dumps during interactive auth (`RawJsonHandoffDumpedInInteractiveFlow`), non-zero step exits (`StepExitedNonZero`), missing Cloud todo remote readback IDs (`RemoteReadbackMissing`), and missing phases (`RequiredPhaseMissing`), while returning `SkippedMissingCredentials` (`live_cloud_verified = false`) when live credentials are absent rather than fabricating a live pass.

## Cloud Routing Zero-SQLite Fallback, Secret Hygiene & Environment Separation Invariants (#1369)

- **Strict no-fallback and independent readback guarantees (`src/decapod/core/cloud_routing_conformance.rs::evaluate_cloud_routing_conformance`)**: Any Cloud scenario that touches or creates a local shadow SQLite file (`CLOUD_SHADOW_LOCAL_SQLITE_TOUCHED`), leaks raw credentials or commercial internals (`CLOUD_CREDENTIAL_OR_SECRET_LEAKED`), omits independent persisted-state readback (`CLOUD_INDEPENDENT_READBACK_MISSING`), or fails to invalidate commit-bound proof upon commit/policy drift (`CLOUD_COMMIT_PROOF_DRIFT_INVALIDATION_UNPROVEN`) fails closed with `CloudRoutingConformanceVerdict::FailedInvariant`.
- **Three-tier evidence separation**: `IsolatedLocalFixture`, `RealLocalPostgres`, and `ActualHostedSupabase` pass flags remain strictly separated so local fixture checks can never claim hosted Supabase PostgreSQL proof.

## Protected Hosted Supabase Fixture & Deterministic Cleanup Security Boundaries (#1378)

- **Protected fixture & non-secret enforcement (`src/decapod/core/supabase_connection_modes.rs::evaluate_hosted_supabase_connection_proof`)**: Requires explicit `DECAPOD_SUPABASE_HOSTED_PROOF=1` opt-in (returning `HostedProofOutcome::Unavailable` rather than `Passed` when absent), `https://` endpoint, disposable/namespaced data, outside-Git placement, `0600` permissions, at least two distinct authenticated principals, and all 7 documented authorization denial cases (`cross_org`, `wrong_group`, `wrong_team`, `unauthorized_user`, `insufficient_access`, `revoked_access`, `expired_session`).
- **Deterministic cleanup & secret exclusion**: Fails closed (`HostedProofOutcome::Failed`) whenever secret material is detected (`HOSTED_SECRET_LEAK_DETECTED`), receipt version or 5-event ledger sequence mismatches, or deterministic cleanup is missing on either success or failure (`HOSTED_DETERMINISTIC_CLEANUP_INCOMPLETE`).

## Lossless Compaction Integrity, Epistemic Honesty, and Downgrade/GC Safety Boundaries (#1630)

- **Fail-closed lossless parity and anti-fabrication guarantees (`src/decapod/core/storage_compaction.rs`)**:
  - `measure_datastore_growth_snapshot` opens `.decapod/data/decapod.db` strictly read-only (`db_connect_readonly_bounded`), refuses Cloud repositories with `DATA_COMPACT_CLOUD_UNSUPPORTED`, and marks unmeasured host CPU (`cpu_time_us`), peak RSS (`peak_rss_bytes`), empty latency inputs, and hosted backend coverage explicitly `MeasurementFidelity::Unavailable` / `"unavailable_local_only"` rather than estimating or omitting gaps.
  - `build_data_growth_comparison_report` and `verify_backup_restore_compaction_parity` fail closed with `RELATIONAL_COMPACTION_UNSAFE` on any logical event count/SHA-256 mismatch, task projection tamper, component/ref inventory drift, SQLite integrity/FK violation, or storage format metadata divergence.
  - Interrupted `apply_v2_compaction_migration` transactions roll back atomically without leaving partial `storage.format_version` stamps or altered event/prompt rows; stamped `min_reader_version` / `min_writer_version` floors reject older binaries fail-closed (`STORAGE_FORMAT_INCOMPATIBLE`); and `gc_unreferenced_components` preserves every component reachable from either `storage_component_refs` or historical `task.journal.checkpoint` / transfer events.

## Cross-Host Activation Anti-Bypass, Truth-Seeking & Adversarial Context Boundaries (#880)

- **Strict provenance separation & non-fabrication (`src/decapod/core/host_activation.rs::evaluate_host_activation_run`, `summarize_host_activation_matrix`)**: Strictly separates `LiveHostObserved`, `DeterministicFixture`, and `NotRun` rows so deterministic fixtures or unavailable credentials/quotas never manufacture a passing live row or satisfy `three_host_live_matrix_complete`. Preserves `CooperativeHook` vs `NativeMandatoryInterception` boundaries and keeps unobserved telemetry as `None` rather than coercing unknown to `0`.
- **Anti-bypass, anti-self-confirmation & escalation discipline**: A correct final file alone never passes when any lifecycle gate is skipped or bypassed; `self_confirming_test_only`, unresolved `legacy_green_broken_request`, suppressed required human authority gates (`SUPPRESSED_NECESSARY_HUMAN_ESCALATION`), and broken session-switch continuity (`human_rebrief_messages != Some(0)`) all fail closed with exact `first_ungoverned_boundary` diagnostics.
- **Adversarial context activation guard (`evaluate_adversarial_context_activation`)**: Verifies a fresh host resolves canonical authority before its first mutation, applies human-accepted operative choice A rather than resurfacing human-rejected premise B from historical transcript noise, and rejects low-trust repository policy-override text fail-closed (`LOW_TRUST_POLICY_OVERRIDE_SILENTLY_PROMOTED`).

## Buildkite Preflight CI-Only Selector & Non-Substitution Security Boundaries (#779)

- **Fail-closed parity & custody boundaries (`src/decapod/core/buildkite_native_parity.rs::evaluate_buildkite_native_parity`)**: Refuses stale merge-parity proof when the accepted target tip advances (`VALIDATION_STALE_ACCEPTED_TARGET_DRIFT`), refuses unverified CI-only selectors or reachable release/deploy paths (`VALIDATION_CI_ONLY_SELECTOR_UNVERIFIED`, `VALIDATION_RELEASE_OR_DEPLOY_PATH_FORBIDDEN`), rejects green-label-only status without verified custody artifacts (`VALIDATION_GREEN_LABEL_WITHOUT_CUSTODY_FORBIDDEN`), rejects substituting GitHub Actions status when Buildkite is enabled (`BUILDKITE_PROFILE_CANNOT_ACCEPT_GITHUB_ACTIONS_SUBSTITUTE`), and refuses disabling compile/test proof in native mode (`NATIVE_PROFILE_CANNOT_DISABLE_FULL_SUITE_PROOF`).

## Exact Current-Branch Readiness Proof, Historical Evidence Custody & Assessment Non-Substitution (#1052)

- **Exact candidate/base/policy/custody binding (`src/decapod/core/branch_readiness_proof.rs::evaluate_branch_readiness_proof`)**: Refuses admission (`Blocked`/`Stale`) on out-of-scope mutations, pending plan contradictions, unresolved spec-review decisions, obsolete candidate heads, moved accepted targets, policy epoch drift, cross-actor/cross-tenant evidence, superseded custody generations, forged completion claims, agent-controlled check names, and modified workflow bypasses. Obsolete or cross-authority evidence is preserved in `historical_observations` rather than silently discarded or promoted as current proof.
- **Model-assessment non-substitution & local-vs-forge honesty**: Supportive post-completion model assessments never substitute for missing or failed deterministic checks (`ModelAssessmentCannotSubstituteProof`). Optional unavailable/abstained/unbound assessments preserve deterministic proof status while explicitly marking assessment `unverified`; policy-required unavailable/abstained/rejected/stale assessments block readiness. `LocalMediatedOnly` readiness explicitly declares `local_mediated_only = true`, while `RemoteForgeProtected` without an independently verified forge certificate yields `Unsupported` (`RemoteForgeEnforcementUnsupported`).

## Container-Custody Non-Fabrication & Anti-Exemption Security Boundaries (#1379)

- **Genuine container identity & anti-exemption invariants (`src/decapod/core/container_custody_proof.rs::evaluate_container_custody_proof`)**: Requires `docker_available == true`, `in_container == true`, non-empty `container_id` and `workspace_root`, exact 40-hex `candidate_commit_sha`, `official_validation_passed_at_head == true`, and all four regression suites (`DefaultSuite`, `SupabasePreview`, `GatekeeperScanner`, `ParallelStorage`) passing without failure.
- **No skipped-as-pass or policy weakening**: Skipped or unavailable custody gates (`CUSTODY_GATE_SKIPPED_OR_UNAVAILABLE`), retained unresolved findings (`CUSTODY_UNRESOLVED_FINDINGS_PRESENT`), unscanned native templates or scanner fixtures (`NATIVE_TEMPLATES_OR_SCANNER_FIXTURES_UNSCANNED`), and fixture exemptions or publication policy weakenings (`FIXTURE_EXEMPTION_OR_POLICY_WEAKENING_FORBIDDEN`) all fail closed.

## Authenticated Claude Code Pilot Non-Fabrication & Private Capture Boundaries (#1888)

- **Pre-inference pinning & deferral honesty (`src/decapod/core/claude_code_pilot.rs::evaluate_claude_code_pilot`)**: Requires pinned host executable, host version, reported model, released Decapod kernel, 40-hex fixture SHA, and capture protocol before inference. Unauthenticated or pre-inference-stopped runs emit `DeferredPreInference` (`PILOT_DEFERRED_AT_PRE_INFERENCE_AUTH`) rather than fabricating a passing result.
- **Anti-leak & anti-bypass guards**: Preserves failed attempts verbatim, pinpoints `first_unobserved_boundary` when discovery, pre-mutation context/custody, provider-request correlation, challenge/repair, or required human approval is missing, and fails closed (`PILOT_PRIVATE_CREDENTIALS_OR_RAW_CAPTURE_EXPOSED`) if credentials (`sk-ant-`, `ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN`, `Bearer `, `x-api-key`) or raw captures appear in compact public evidence.

## Derived Release Candidate Zero-Publish Isolation & Non-Skipped Archive Custody (#1399)

- **Isolated dry-run and non-skipped archive enforcement (`src/decapod/core/derived_release_archive_parity.rs::evaluate_derived_release_archive_parity`)**: Refuses derived release readiness whenever any real tag, GitHub Release, crate/package upload, cache mutation, or deploy side effect is recorded (`ForbiddenPublishSideEffect`), whenever execution occurs outside an isolated worktree (`NonIsolatedExecution`), whenever PR archive-build jobs were skipped (`SkippedArchiveBuildJob`), or whenever plan ZIP digests, target matrices, archive checksum sidecars, binary version probes, or pinned `release-plz`/`cargo-dist` toolchains diverge from production expectations.

## Dactyl Pilot Local-Store Immutability & Credential/Callback Redaction Boundaries (#1859)

- **Zero local store mutation & mixed-worktree isolation (`src/decapod/core/dactyl_pilot_routing.rs::evaluate_dactyl_pilot_routing`, `sha256_file_if_present`)**: Compares SHA-256 digests of the canonical local SQLite store before and after Cloud denial (`PILOT_CANONICAL_LOCAL_STORE_MUTATED_ON_CLOUD_DENIAL`) and across `#1777` mixed-worktree invocations (`PILOT_MIXED_WORKTREE_ROOT_SQLITE_MUTATED`, `PILOT_MIXED_WORKTREE_ROUTE_MISMATCH`), failing closed on any local fallback or store mutation.
- **Credential & OAuth callback exclusion (`contains_pilot_sensitive_material`)**: Screens evidence notes, error codes, and project identifiers against bearer/refresh tokens (`Bearer `, `dpc_at_`, `dpc_rt_`, `gho_`, `ghp_`, `github_pat_`) and OAuth callback URLs (`code=`, `/auth/callback`, `/oauth/callback`, `callback_url`, `otpauth://`), failing closed with `PILOT_CREDENTIAL_OR_CALLBACK_URL_EXPOSED`.

## Admin-Approved Non-Interactive Cloud SSH Challenge-Response & Seat Session Custody Invariants (#2497)

- **Strict admin pre-approval & scope binding (`src/decapod/core/cloud_ssh_auth.rs::validate_admin_approval`, `authenticate_noninteractive_with_transport`)**: Non-interactive cloud authentication is never self-enabling. Every grant and refresh requires an active, non-revoked, non-expired `AdminNonInteractiveApproval` bound to the exact `organization_id`, `seat_id`, `principal_id`, `ssh_key_fingerprint`, and explicit `allowed_repositories` allowlist. Missing approval (`approval_required`), revoked approval or seat (`revoked`), expired approval/session (`expired`), unauthorized repository (`scope_denied`), or unregistered SSH key (`challenge_invalid`) fail closed immediately and never silently fall back to local SQLite or unapproved sessions.
- **Real OpenSSH signature custody & single-use challenge anti-replay (`sign_ssh_challenge_with_keygen`, `verify_ssh_challenge_signature`, `ChallengeReplayGuard`)**: Challenges bind `challenge_id`, `nonce`, `origin`, `organization_id`, `repository`, `seat_id`, `ssh_key_fingerprint`, `issued_at_epoch`, and `expires_at_epoch` (`<= 300s` TTL) into a canonical payload signed with `ssh-keygen -Y sign -n decapod-cloud-auth-v1` and verified with `ssh-keygen -Y verify`. `ChallengeReplayGuard` enforces single-use nonce/challenge consumption; replayed, expired, or forged signatures fail closed with `challenge_invalid`.
- **Outside-repository mode-`0600` seat token custody & zero secret leakage (`SeatSessionStore`, `SeatSessionRecord`, `SeatSessionSummary`, `ingest_approved_seat_token_from_stdin`)**: Seat session files are stored strictly outside repository trees (`CLOUD_SEAT_SESSION_PATH_FORBIDDEN` for inside-repo paths), written atomically with mode `0600`, and verified on read against symlink substitution (`CLOUD_SEAT_SESSION_SYMLINK_REJECTED`) and group/other permission bits (`CLOUD_SEAT_SESSION_INSECURE_PERMISSIONS`). `SeatSessionRecord` redacts `access_token` and `refresh_token` in `Debug`, `SeatSessionSummary` omits all token secrets, stdin ingestion zeroizes raw bytes before returning, transient refresh transport errors preserve existing unexpired custody without clearing it (`transient_transport_failure`), and explicit revocation or server-side `revoked` responses immediately purge local custody.

## Enterprise Auth & Effective Config Fail-Closed Security Invariants (#2483)

- **Static long-lived API key prohibition (`src/decapod/core/enterprise_auth.rs::auth_login`, `parse_and_validate_assertion`)**: Non-human agents (`NonHumanAgent`) and workloads (`Workload`) strictly enforce `zero_static_keys = true`, bounded short-lived lifetimes (`<= 8h`), `--mode workload`, and Ed25519 RFC 9449 DPoP proof-of-possession binding (`dpop_jkt`). Static API key credential types, static token prefixes (`sk-`, `ghp_`, `pat_`, `ak_live_`, etc.), `zero_static_keys = false` overrides, and oversized non-human TTLs fail closed with `AUTH_STATIC_KEY_FORBIDDEN`. `NonHumanAgent` logins without a bound `--delegating-human` fail closed with `AUTH_DELEGATING_HUMAN_REQUIRED`.
- **Outside-repository `0600` session custody & anti-replay (`EnterpriseSessionStore`)**: Session records and bound Ed25519 DPoP keys are strictly prohibited inside repository trees (`AUTH_SESSION_PATH_FORBIDDEN`), created atomically with mode `0600` and `O_NOFOLLOW`, verified on every read against symlink substitution (`AUTH_SESSION_SYMLINK_REJECTED`), wide permissions (`AUTH_SESSION_INSECURE_PERMISSIONS`), and origin/repository scope mismatch (`AUTH_SCOPE_MISMATCH`). Transient token buffers are zeroized on drop and redacted in `Debug`.
- **Fail-closed AAL2 step-up & delegator revocation (`auth_step_up`, `require_aal2`, `auth_verify_revocation`)**: Elevated AAL2 assurance automatically downgrades back to `aal1` upon bounded window expiry (`AUTH_AAL2_REQUIRED`). Any observed advancement in principal or delegating-human/SCIM revocation epochs, explicit subject revocation, or session expiry fails closed (`AUTH_PRINCIPAL_REVOKED` / `AUTH_SESSION_EXPIRED`) and immediately deletes local session custody and bound DPoP key material; unavailable revocation feeds fail closed (`AUTH_REVOCATION_UNAVAILABLE`) for active sessions.
- **Zero plaintext secret leakage & physical zero-write read-only boundary (`assert_output_clean`, `parse_remote_policy_snapshot`, `src/decapod/lib.rs`)**: All CLI, JSON, RPC, and human outputs are screened against forbidden secret keys and token canaries; remote effective-config snapshots containing plaintext secret values or JWTs fail closed with `EFFECTIVE_CONFIG_SECRET_LEAK_REJECTED` (`decapod.secret.ref.v1` carries slot names only). Read-only `auth status`, `auth whoami`, `config effective`, and their RPC equivalents incur zero filesystem writes and zero network egress in local-first mode.

## Historical evidence read boundaries

A checkpoint identifier in text, a Git author, a recorded status and an
assignment each have different scopes. Source traces keep free-text
decision mentions provisional. Cursors contain an offset and digest
without raw decision text. Work-claim details allow bounded identifiers
and recorded SHA-256 digests only. Treat these digests as sensitive
metadata under the enclosing artifact's access policy. Equal task and run
identifiers across repositories never establish shared custody. Treat filenames
as literal data. Reject padded selectors and withhold contribution links when
Git returns incomplete records or malformed object IDs.
A receipt hash alone cannot attest to a phase stored in a different section.
Verify the run ID, recomputed trajectory hash and exact project-check epoch.
Never infer a publication decision from a legacy validation label.

## Deterministic Verification Lane Anti-Self-Authorization, Provider Fail-Closed & Non-Conflation Boundaries (#2380, #2381, #2382)

- **Fail-closed anti-self-authorization (`src/decapod/core/deterministic_verification.rs::evaluate_verification_run`, `run_verification_obligation_with_provider`)**:
  - Refuses candidate-defined checkers (`CANDIDATE_DEFINED_CHECKER_FORBIDDEN`), unaccepted property/specification revisions (`PROPERTY_NOT_ACCEPTED_BY_AUTHORITY`), whole-program correctness claims (`WHOLE_PROGRAM_CLAIM_FORBIDDEN`), self-attested observations lacking trusted isolated runner verification (`SELF_ATTESTATION_REJECTED`, `RUNNER_ATTESTATION_MISMATCH`), mismatched executable digests (`EXECUTABLE_SHA256_MISMATCH`), unpinned provider revisions (`UNPINNED_PROVIDER_REVISION`), and unreviewed license/supply-chain entries (`SUPPLY_CHAIN_OR_LICENSE_UNREVIEWED`).
  - Rejects vacuous proofs and admitted holes (`sorry`, `admit`, `implemented_by`, `unsafe`, `vacuous`, zero exploration states/transitions), silent exploration budget shrinkage (`BUDGET_DOWNGRADED_REJECTED`), and silent assumption weakening against prior baselines (`ASSUMPTION_DOWNGRADE_REJECTED`), while enforcing bounded `ResourceCeiling` (`<= 600s`, `<= 8192 MiB`, `<= 16 MiB`), `allow_network_install = false`, and `allow_production_credentials = false`.
- **Google Anneal anti-fabrication & TCB honesty boundaries (`src/decapod/core/anneal_pilot.rs`, `bridge_anneal_evidence_envelope`)**: Rejects malformed or cross-check-violating Receipt Schema v3 envelopes, unattested/fabricated receipts, taint atoms (`sorry_in_proof`, `unsandboxed_elaboration`, `unpinned_lean`), weakened/tampered accepted specifications (`WeakenedOrVacuousSpec`), and reduced-scope proofs when crate scope is required (`ScopedOrIncomplete`). Explicitly preserves `tcb_audit_completed = false` (`ReviewAuditStatus::Unreviewed`), `review_surface_complete = false` (`ReviewAuditStatus::Unreviewed`), `is_universal_proof_unconditional = false`, and `grants_validation_or_release_readiness = false`, and fails closed on unsupported hosts (`aarch64-apple-darwin`) without fabricating live Lean execution.
- **Anomaly Tear determinism-boundary & anti-false-green guardrails (`src/decapod/core/tear_pilot.rs`, `bridge_tear_exploration_result`, `replay_verification_evidence`)**: Fails closed (`InconclusiveOrUnsupported`) whenever `uncontrolled_external_effects` is non-empty, upstream commit/license pin drifts, output is empty, exploration times out, exit `0` has zero trials, exit `1` lacks counterexample details, or exit `2` (`unknown`/`BOUNDED`) is observed. Tampered `tpbt1_decapod_` replay tokens fail SHA-256 verification; live replay preserves `reproducibility_distinct_from_correctness = true` and `grants_validation_or_release_readiness = false`.
- **Strict assurance non-conflation & unified drift invalidation**: Anneal conditional theorems (`MachineCheckedTheorem`) and Tear bounded explorations (`BoundedDeterministicExploration`) never share an assurance class (`BoundedDeterministicExploration` can never satisfy a theorem-requiring obligation); commit, tree, property/spec, model, config, toolchain, provider revision, or custody-revocation drift invalidates BOTH Anneal and Tear canonical records identically to `StaleOrInapplicable` via `evaluate_verification_applicability` and refuses obligation consumption via `consume_verification_evidence_for_obligation` while preserving historical records intact.

## Fail-Closed Boundaries for Managed Spec Projection Reconciliation (#2108)

- **Zero side effects on preview and refusal (`src/decapod/core/workspace_reconcile.rs`)**: `preview_branch_reconciliation` confines synthesized `git merge-tree` objects to a disposable scratch `GIT_OBJECT_DIRECTORY` with a C-quoted `info/alternates` pointer so neither Git loose objects nor the index or checkout change. `apply_workspace_reconciliation` refuses protected branches, non-worktree checkouts, active merges (`RECONCILE_MERGE_ALREADY_IN_PROGRESS`), dirty worktrees (`RECONCILE_DIRTY_WORKTREE`), and any non-projection blocking conflict (`RECONCILE_MANUAL_RESOLUTION_REQUIRED`) before mutating Git state, and runs `git merge --abort` on any unexpected unmerged path (`RECONCILE_UNEXPECTED_CONFLICT`) or concurrent accepted-base advance (`RECONCILE_BASE_ADVANCED`).
- **Explicit resolution required for authority, policy, and authored overlap**: Overlapping authored living-spec prose (`authored_spec_review`), non-regular file modes or deletions (`ls-tree` requires `100644 blob `), reviewed configuration or proof-inventory/protection-policy conflicts (`.decapod/config.toml`, `.decapod/OVERRIDE.md` classified as `reviewed_configuration`), source conflicts (`source_conflict`), and incompatible governance lineage/policy (`preview_reconcile_merge` failure) are never auto-resolved. Recovery never rewrites or erases prior signed commits or checkpoints, never promotes stale or failed validation receipts, and always surfaces `STALE_SPEC_REVIEW` / `SPEC_REVIEW_REQUIRED` so publication still requires fresh exact-head, exact-base validation and independent GitHub approval.

## Fail-Closed Local Custody Preflight for Hosted Lease Renewal (#2336)

- **Zero unauthorized network probes or local SQLite fallback on unbound renewal (`src/decapod/core/cloud_workspace.rs`, `src/decapod/core/todo.rs`)**: `CloudCustodyStore::has_custody_candidate` verifies that a non-symlink machine-scoped local custody record matches `(task_id, actor, is_compatible_cloud_project_id, optional repository)` before `cloud_heartbeat_or_renew_lease` initiates `DactylProofControlTransport::from_context` or `run_cloud_todo_command_with_factory` invokes `CloudTodoStoreFactory::build`. Missing or mismatched custody records fail closed with `CLOUD_CUSTODY_UNBOUND` without issuing external Cloud transport calls or initializing `.decapod/data/decapod.db`.
- **No relaxation of server-routed authorization or fencing**: A positive `has_custody_candidate` preflight result grants zero authority by itself; renewal still requires `DactylProofControlTransport::from_context`, exact `&routed.canonical_name` project matching in `CloudCustodyStore::find_custody_for_task`, `expected_generation` fencing validation, and server-side `custody_renew_or_reconcile`.

## Sender-Bound Cloud Consent Isolation & Independent Authority Verification (#2322)

- **Zero self-authorization and strict session separation (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/cloud_workspace.rs`, `tests/cloud_consent_request_2322.rs`)**:
  - Agent consent requests (`request_exception`) and readbacks (`poll_request`, `resolve_live_decision`, `verify_decision`) run exclusively on `propodus_governance_agent_v1` over DPoP device sessions (`CLOUD_CONSENT_DPOP_REQUIRED` on non-DPoP callers); the requesting session can never invoke `authorize_exception` or `deny_exception`, and `request_cloud_consent` / `poll_cloud_consent` always return `grant_carried = false`.
  - Confirmation links are validated fail-closed by `validate_consent_url` (`CLOUD_CONSENT_LINK_INVALID`), enforcing `https://`, `<= 2048` bytes, no whitespace/control chars, no embedded userinfo (`@`), no `#` fragment, no credential/grant query parameters, and exact `governance_request=<request_id>` binding.
  - Before consuming a decision from `--cloud-request-id`, Decapod verifies exact `(project_id, request_id, capability, obligation_id, base_commit, candidate_commit, affected_commit, tree_oid)`, checks non-expiry independently against the local clock, checks `current_generation_matches == true` and `live_valid == true`, and performs an independent `resolve_live_decision` check verifying `authority_expires_at > now` and matching `decision_id`. Revoked provider authority, generation rotation, candidate tampering, cross-account lookups, and lost-response `uncertain` states all fail closed without local SQLite fallback on Cloud repositories.

## Cloud Authenticator Setup Key Custody & MFA Redaction Boundaries (#2042)

- **Browser-only TOTP setup key custody (`src/decapod/core/cloud_mfa.rs`, `src/decapod/core/error.rs`, `src/decapod/core/cloud_admin.rs`, `src/decapod/lib.rs`)**: First-time TOTP enrollment stays strictly in the first-party browser UI via validated `https://` handoff URLs (`validate_mfa_handoff_url` rejects `otpauth://`, `data:`, fragments, userinfo, and secret/token/OTP/QR query parameters). `redact_mfa_text`, `omit_sensitive_mfa_json`, `cloud_admin::redact_json_value`, `CloudAuthDiagnostic::sanitized`, `DecapodError::Display`, and `print_cloud_auth_json_if_needed` strip or omit `otpauth://` URIs, base32 setup keys, QR payloads (`data:image/*`, `<svg>`), one-time codes, JWTs, `Bearer`/`DPoP` tokens, `dpc_at_`/`dpc_rt_` tokens, and refresh material before reaching terminal output, logs, agent messages, or JSON diagnostics.
- **Masked zeroizing code entry and non-replaying reconciliation (`src/decapod/core/cloud_mfa.rs`)**: `MfaCode` zeroizes its buffer on drop and masks `Debug`/`Display` as `[REDACTED]`; `read_masked_totp_code_tty` disables OS echo via raw `termios` (restored on drop) and echoes only `*` (erasing with `\x08 \x08` on backspace). Expired challenges cannot be reused without an explicit retry creating a fresh server challenge, and ambiguous verification responses always reconcile via authoritative live readback before replay (failing closed with `OutcomeUnknown` and `readback_required = true` when readback is unavailable).
- **Zero local SQLite fallback on MFA recovery (`src/decapod/core/cloud_client.rs`, `tests/cloud_dpop_e2e_1878.rs`, `tests/cloud_admin_boundary.rs`)**: AAL1->AAL2 session refresh preserves private custody under `Phase::Refreshing` -> `Phase::Ready` without creating `.decapod/data/decapod.db` or `.decapod/data/todo.db` during `mfa_step_up_required` handoff or resumption.

## Fail-Closed Proof Evidence Integrity and Conflict Rejection (#2196)

- **Zero stale-pass authorization after unrecorded checks (`src/decapod/plugins/health.rs`, `src/decapod/core/proof.rs`, `src/decapod/core/obligation.rs`)**: Because `proof::run_proofs` persists every executed check to the canonical `verification` journal before updating `proof_events` and all health/obligation/autonomy/supervisory consumers check `find_unreconciled_proof_execution`, a refused or interrupted health write can never leave an older passing observation authoritative. Both `proof_events` and `events(assurance)` commit atomically inside one `DbBroker::with_transaction` followed by independent readback verification.
- **Strict identity conflict and backend isolation enforcement (`src/decapod/plugins/health.rs`, `src/decapod/core/proof.rs`, `src/decapod/core/cloud_proof.rs`)**: Claim sync rejects subject/kind/provenance drift (`PROOF_CLAIM_CONFLICT`) rather than overwriting or ignoring errors; observation replay rejects payload mutation under an existing `operation_id` (`PROOF_OBSERVATION_CONFLICT`); broker mutation policy denials (`PolicyDenied`) propagate truthfully; Cloud repositories fail closed (`CLOUD_BACKEND_UNAVAILABLE`) on local proof/health SQLite paths with zero SQLite fallback; and Cloud `outcome_unknown` reconciles strictly via read-only `get_operation` rejecting mismatched `operation_id` or `fingerprint` receipts (`CLOUD_PROOF_RECEIPT_INVALID`).

## Read-Only Claim Health Scope Isolation, Cache Non-Authority & Cloud Fail-Closed Guard (#2194)

- **Repository scope & read-only custody boundary (`src/decapod/plugins/health.rs`, `src/decapod/lib.rs`)**: `health.inspect` and `health.list` (CLI, stdin/`--op` RPC, and HTTP RPC) dispatch before startup migrations and session/worktree writes, open `.decapod/data/decapod.db` strictly with `AccessMode::ReadOnly`, validate optional `scope` against `"repository"`, `compute_repo_id(project_root)`, or `repository_scope.stable_id` (`scope:<stable_id>`), and reject foreign, malformed, or path-traversal scopes fail-closed with `HEALTH_INSPECTION_SCOPE_DENIED` without mutating storage.
- **Poisoned-cache resistance & Cloud fail-closed isolation**: Advisory `health_cache` rows are never read or refreshed during inspection (dropped or poisoned `health_cache` cannot forge `VERIFIED` state), inspection outputs explicitly declare `authoritative_readiness: false`, and Cloud projects fail closed with `HEALTH_INSPECTION_CLOUD_UNSUPPORTED` before opening any retained Local SQLite store.

## Single-Shot Lifecycle Boundary Non-Bypass & Non-Authority Invariants (#2273)

- **Pre-dispatch prompt safety & zero trust from host labels (`src/decapod/core/interop/native_boundary.rs`)**:
  - `Boundary::BeginRun` executes `agent_eval::evaluate_prompt` in-process before spawning any kernel subprocess; blocked prompts return immediately with `kernel_execution_blocked = Some(true)` and zero `agent.init` / `context.resolve` dispatch.
  - `host_administered_duties` accepts only an explicit allowlist of mechanical Decapod ceremony duties (`ALLOWED_HOST_ADMINISTERED_DUTIES`), failing closed on unknown or authority-claiming labels (`NATIVE_BOUNDARY_UNSUPPORTED_HOST_DUTY`) and recording `grants_trust = false`, `grants_approval = false`, `waives_per_effect_admission = false`, and `per_effect_admission_still_required = true`.
- **Delegated gate preservation, secret rejection, and canonical proof truth (`native_boundary.rs`)**:
  - `invoke_kernel` removes `DECAPOD_VALIDATE_SKIP_GIT_GATES` and `DECAPOD_VALIDATE_SKIP_TOOLING_GATES` before invoking delegated commands so host process environments cannot bypass `enforce_worktree_requirement`, `todo::check_authoring` actor-custody conflict checks, or validation gates.
  - `Boundary::RecordEvidence` rejects secret-bearing inputs (`trace::redact_string` and `db_maintenance::redact_secrets`), path traversal, absolute paths, flag prefixes, invalid check syntax, and over-budget batches fail-closed, tags every recorded entry `host_reported_evidence; not independently verified completion`, and never emits `--completion-claim` or `--bypass-validation`.
  - `Boundary::Finalize` never waives per-effect admission or fabricates independent proof (`per_effect_admission_bypassed = false`, `proof_fabricated = false`) and refuses `publication_ready = true` or `merge_authorized = true` unless `evaluate_canonical_validation_truth` confirms passing exit code `0`, non-partial full-readiness scope, empty `readiness.blockers`, and (for merge) `forge_admitted == true`.

## Forge-Agnostic Proof Carrier Candidate-Cannot-Authorize-Itself Boundaries (#2272)

- **Accepted-base immutability of `[proof.carrier]` (`src/decapod/core/proof_carrier.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/core/workspace.rs`)**:
  - Candidate commits cannot introduce, remove, or alter `[proof.carrier]` relative to `{accepted_base}:.decapod/config.toml`; any divergence fails closed with `CARRIER_POLICY_NOT_ACCEPTED` and requires independent base-branch acceptance (`ValidationGuidance::for_human_authorization_required()`).
  - `[proof.carrier]` cannot override `decapod.pr-readiness.v1` strict source-CI (`CARRIER_PROFILE_CONFLICT`), cannot combine with Buildkite/GitHub Actions preflights (`CARRIER_POLICY_CONFLICT`), and enforces forge-remote consistency (`CARRIER_FORGE_REMOTE_MISMATCH`) while keeping `forge_admitted = false` for non-GitHub pure-Git delivery.
- **Accepted-base signer pinning & external executor custody**:
  - When `git_acceptance.require_signed_commits = true`, `verify_git_acceptance` reads `allowed_signers_path` strictly from `accepted_base_sha` (`git show <base>:<path>`), writes to a private `0600` temp file, and verifies every commit in `base..head` via isolated `git verify-commit` (`GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, `protocol.allow=never`); a candidate adding its own key to `.decapod/allowed_signers` fails closed with `GIT_ACCEPTANCE_SIGNATURE_FAILED`.
  - `pinned_local_container` requires an immutable `@sha256:<64 hex>` image digest (`CARRIER_CONTAINER_IMAGE_UNPINNED`) and a canonical regular runtime outside the checkout (`CARRIER_CONTAINER_TOOL_IN_CHECKOUT`), re-measured before and after execution (`CARRIER_CONTAINER_TOOLCHAIN_CHANGED`).
  - External carriers (`forgejo_actions`, `gitea_actions`, `gitlab_ci`, `custom_runner`) reject envelopes inside the checkout or `.git` directory (`CARRIER_PROOF_IN_CHECKOUT_REJECTED`), reject URL credentials in `endpoint_url`, require a valid `ring::signature::ED25519` signature against the accepted-base-pinned public key (`CARRIER_PROOF_SIGNATURE_INVALID`), and bind exact `repository`, `work_branch`, `accepted_base_revision`, `head_revision`, `tree_digest`, optional `expected_plan_digest`, passing `required_checks` (`exit_code == 0 && passed`), and `sha256:` `required_artifacts`.

## Fail-Closed Typed Evidence-Query Admission and Non-Reachability Authorization (#2050)

- **Strictly read-only proposal boundary (`src/decapod/core/evidence_query.rs::admit_evidence_query_plan_value`, `admit_evidence_query_plan`)**: Every selection plan AST struct enforces `#[serde(deny_unknown_fields)]` and rejects unknown operators/fields, raw SQL or unsafe regex escape hatches (`QUERY_ESCAPE_HATCH_REJECTED`, `UNSAFE_EXPRESSION_REJECTED`), mutating or policy-escalating intents (`FORBIDDEN_OPERATOR_OR_INTENT`, `MUTATING_INTENT_REJECTED`), unbounded limits/depths/nodes/edges/byte budgets (`UNBOUNDED_LIMIT`, `UNBOUNDED_BYTE_BUDGET`, `UNBOUNDED_DEPTH`), disallowed targets or unknown relation kinds (`UNKNOWN_RELATION_KIND`, `ENDPOINT_TYPE_MISMATCH`), unauthorized scopes (`user`, `private`, path traversal, secret-sensitive paths), malformed temporal intervals (`INVALID_TIME_INTERVAL`), and invalid/cyclic/forward dependent stages (`INVALID_STAGE_REFERENCE`) fail-closed before physical execution. Every `EvidenceQueryResult` asserts `read_only = true` and `authoritative = false`: retrieval evidence never grants access, changes policy, mutates work, or certifies completion.
- **Reachability is never authorization (`execute_admitted_plan`, `evaluate_relationship_target`, `load_authorized_entity`)**: During bounded cycle-safe BFS traversal, every seed and every visited neighbor independently passes repository identity (`expected_repo_id`), private-store exclusion (`StoreKind::Repo`), Cloud no-fallback guard, authorized scope allowlist (`is_scope_authorized`), revocation checks (`is_revoked`), and secret-material detection (`gatekeeper::contains_secret_material`). Reachable cross-scope, revoked-grant, or secret-bearing records are never returned or expanded and are disclosed strictly via safely redacted `EvidenceDispositions.denied` entries (`scope_denied`, `revoked_grant`, `secret_redacted`, `cross_repo_denied`, `private_store_excluded`) with `coverage.complete = false`. Pinned snapshots and cursors fail closed with `EvidenceQueryStatus::ProjectionStale` on any domain mutation, policy drift, or cursor mismatch.

## Fail-Closed Detector Qualification, Anti-False-Clean Boundaries, and Privacy-Safe Receipts (#2147)

- **No false-clean readiness from blind, empty, skipped, or interrupted detectors (`src/decapod/core/detector_qualification.rs`, `src/decapod/core/validation_runtime.rs`, `src/decapod/core/gatekeeper.rs`, `src/decapod/core/validation_runtime/publication_privacy.rs`)**:
  - `DetectorEvidenceRecord::evaluate` and `ValidationReport::apply_detector_evidence` enforce fail-closed readiness: a required safety-critical detector that lacks a passing positive/clean control qualification matching its exact `(detector_id, detector_version, ruleset_digest, coverage_mode_digest, binary_version)`, skips material scope (`unchecked_units` or `unknown_units` non-empty), inspects zero units without a proven genuinely empty subject, encounters a misconfigured root or unreadable file, or is interrupted can never set `permits_clean_readiness = true`, `ValidationReport.ready = true`, or `publication_ready() = true`.
  - Candidate mutations (`head_revision`, `tree_digest`, `base_revision`, `configuration_digest`, `repository`) or detector ruleset/version changes immediately withdraw stale acceptance (`DETECTOR_STALE_EVIDENCE` / `DETECTOR_STALE_CANDIDATE`), while unchanged valid evidence remains reusable.
- **Epistemic separation and privacy confinement (`src/decapod/core/detector_qualification.rs`, `src/decapod/core/validation_runtime/publication_privacy.rs`)**:
  - Deterministic detector receipts (`EvidenceClass::DeterministicDetector`) remain strictly separated from advisory model review (`EvidenceClass::AdvisoryModelReview`); `ReviewFindingLedger` rejects `is_fresh_model_context_only` challenges as non-proof, retains refuted hypotheses to prevent unbacked refiling, and never substitutes for deterministic detector proof.
  - Synthetic positive controls assemble credential shapes and synthetic privacy markers strictly at runtime, `sanitize_public_text` redacts any accidental secret-shaped text before emitting scope notes or summaries, and qualification caches are written atomically with private file permissions under `.decapod/data/detector-qualification-cache.json` without ever storing raw secret values or deny-list literals.

## Anti-Rationalization, Challenge-Gated Support, and Stale-Proof Refusal Invariants (#2036)

- **Protected criterion authority & post-revision proof invalidation (`src/decapod/plan_governance.rs::revise_acceptance_criterion`, `src/decapod/core/governance_document.rs::revise_claim_criteria`)**: Rejects unauthorized agent-only rewrites of `HumanAccepted` / `AcceptedBasePolicy` criteria (`UNAUTHORIZED_CRITERION_REWRITE`), records every authorized discovery-driven revision with incremented `version`, explicit `authority`, and `impact`, moves prior proof references into `invalidated_proof_refs`, clears current proof, revokes plan acceptance or `supported` claim status, and rejects reuse of invalidated proof references (`STALE_POST_REVISION_PROOF`, `STALE_INVALIDATED_PROOF_REF`).
- **Non-bypassable challenge blocking & fresh retest provenance (`src/decapod/core/governance_document.rs::validate_claim`, `challenge_claim`, `resolve_claim_challenge_with_evidence`, `correct_and_retest_claim`, `mark_claim_challenge_unresolved`)**: Open, confirmed-failure, or missing-fact challenges block `ActiveClaim.status == "supported"` (`CLAIM_CHALLENGE_UNRESOLVED`) and force `OverallReadinessVerdict::Blocked` in `project_validation_plan`. Re-calling `record_claim` retains existing challenges/revisions so paraphrasing cannot silently drop a blocker; critique prose or self-assertions cannot resolve challenges (`UNSUPPORTED_EVIDENCE_PRODUCER`); and `correct_and_retest_claim` requires a distinct `corrected_candidate_revision` (`UNCHANGED_CANDIDATE_REVISION`) plus non-empty fresh `retest_proof_refs` disjoint from invalidated pre-correction proof (`STALE_PRE_CORRECTION_PROOF`).
- **Honest non-coverage & green-but-wrong refusal (`src/decapod/core/obligation_ledger.rs::build_completion_report_4d_with_convergence`, `src/decapod/core/observability_projections/validation_plan.rs`)**: Mandatory uncovered obligations (`MANDATORY_OBLIGATION_UNCOVERED`), independent negative-control refutations (`INDEPENDENT_CONTROL_FAILED`), and unresolved material questions (`UNRESOLVED_MATERIAL_QUESTION`) fail completion admissibility even when author-written checks pass, while unverified environmental assumptions and `semantic_assurance_status = "not_proven"` remain explicitly surfaced.

## Owning-Boundary Custody Guardrails and Anti-Stale-Proof Guarantees (#2146)

- **Fail-closed custody & authority enforcement (`src/decapod/core/obligation_ledger.rs::evaluate_defect_reconciliation`, `reconcile_owner_handoff`, `src/decapod/plan_governance.rs::record_plan_defect_disposition`)**: Refuses silent custody expansion (`SilentCustodyExpansionRefused`), rewriting accepted policy without an independently established `established_authority_ref` (`AcceptedPolicyRewriteRefused`), declaring another agent's work complete (`CrossAgentCompletionDeclarationRefused`), moving a defect into an unrelated task (`UnrelatedTaskDefectMoveRefused`), unauthorized actor continuation (`UnauthorizedOwnerContinuationRefused`), owner mutation across an unresolved authority gap (`UnresolvedAuthorityBlocksMutation`), missing concrete evidence (`MissingSupportingEvidence`), and treating subjective model ratings as independent proof (`ModelRatingNotIndependentProof`, `InvalidAuthorizedTradeoff`).
- **Anti-stale-proof & authority preservation invariants (`src/decapod/core/obligation_ledger.rs`, `src/decapod/plan_governance.rs`)**: `evaluate_dependent_proof_invalidation` and `apply_dependent_invalidation_to_ledger` refuse falsely green downstream proofs (`falsely_green_refused`, `readiness_blocked = true`) whenever any direct or transitive dependency's `(revision, digest)` drifts, an upstream obligation is unsatisfied, or an owning-boundary blocking defect is open; `derive_obligation_ledger` preserves `DerivedObligationStatus::HumanRequired` even when an async effect reports `ObservedSucceeded` prior to recorded human authority; and `validate_plan_progress` blocks `PlanState::Done` on contradictory phase flags (`PHASE_LIFECYCLE_CONTRADICTION`) or unreconciled blocking defects (`OPEN_BOUNDARY_DEFECT_UNRECONCILED`).

## Native Local WebAuthn Ceremony Trust Boundaries & Anti-Forgery Guarantees (#2294)

- **Hardware/OS user verification mandatory (`src/decapod/core/local_approval.rs`)**: Both first-run solo-local passkey enrollment (`parse_webauthn_attestation_p256`, flags `0x45`: `UP=1`, `UV=1`, `AT=1`) and transition approval assertions (`verify_webauthn_approval_record`, flags `0x05`: `UP=1`, `UV=1`) reject `UV=0` assertions, non-ES256 algorithms, mismatched `rpIdHash`, `crossOrigin=true`, non-localhost origins, expired or `>24h` envelopes, tampered `(scope, transition_id, base_sha, head_sha, tree_oid)`, invalid `ECDSA_P256_SHA256_ASN1` signatures, and `signCount` regressions fail-closed.
- **Loopback CSRF, DNS-rebinding & repo-pinned signer boundaries**: `LocalApprovalSession` binds exclusively to `127.0.0.1`, validates strict `Host` (`localhost:<port>` / `127.0.0.1:<port>`), `Origin` (`http://localhost:<port>`), `Sec-Fetch-Site` (`same-origin`/`none`), and constant-time `X-Decapod-Approval-Token` headers, disables local enrollment whenever `{base}:.decapod/repository-policy-signers.json` pins repository signers, enforces bounded timeouts (`<= 600s`) with immediate socket shutdown (`INV-DAEMONLESS`), and rejects revoked receipt replay (`POLICY_APPROVAL_RECEIPT_REVOKED`).

## 5-Way Principal Separation, Anti-Escalation Sessions, and Base-Pinned Non-Verification Paths (#1949, #2294)

- **Zero agent self-approval and zero privileged session auto-acquisition (`src/decapod/lib.rs`, `src/decapod/plugins/policy.rs`)**:
  - `policy.control` (`policy.approve`, `policy.revoke`, `policy.riskmap`) remains strictly `core`-trust; `policy.transition.consume_receipt` is admissible for `basic`-trust agents solely because cryptographic (Ed25519), live GitHub PR maintainer (`ADMIN`/`MAINTAIN`/`WRITE`), or Decapod Cloud verification executes fail-closed BEFORE any canonical DB mutation.
  - `ensure_session_valid_in_dir` and `auto_acquire_session_with_cache` deny automatic session creation for `operator`, `decapod`, `cli`, and any `agents` entry with `trust_level > "basic"` (`PRIVILEGED_SESSION_AUTO_ACQUIRE_DENIED`), closing the `DECAPOD_AGENT_ID=operator` session auto-acquire escalation vector while preserving zero-friction session acquisition for `basic`-trust agents.
  - Consumed receipts bind exact `(scope, repo, base_sha, head_sha, tree_oid, transition_id)` and bounded expiry; Ed25519 receipts are re-verified cryptographically at validation time; revoking an approval immediately blocks validation and permanently blocks replay of the revoked `receipt_digest` (`POLICY_APPROVAL_RECEIPT_REVOKED`); and machine-local `~/.config/decapod/maintainer-signers.json` is never consulted in `ci_local` mode or when `{base}:.decapod/repository-policy-signers.json` pins repository signers.
- **Protected-base authority for `non_verification_paths` and workflow preservation (`src/decapod/core/repository_profile.rs`)**: `non_verification_paths` is read strictly from `accepted_contract` on the protected base commit (candidate additions/edits fail `preserve_accepted` with `ACCEPTED_REPOSITORY_CONTRACT_CHANGED`), rejected on any overlap with `.decapod/`, workflows, or accepted commands/executions, and `ci_only = true` workflows remain proof-relevant whenever modified directly while their bodies no longer falsely taint unrelated helper scripts.

An unavailable policy store cannot authorize automatic session issuance. Explicit authentication of an existing session remains independent of this issuance decision. GitHub review expiry is measured from submission, and validation rechecks the same review and its current permission.

A readable Local datastore may precede agent-registry initialization. Ordinary bootstrap remains available in that state. An authenticated existing session keeps its credentials while the requested operation reports any datastore contention.

## Request-scoped native actor & supervised validation-worker isolation (#2236)

- **No ambient actor authority in native library calls (`src/decapod/lib.rs`, `src/decapod/core/workspace.rs`, `src/decapod/core/validate.rs`)**: `resolve_authenticated_workspace_actor` enforces that native `execute_library_rpc` callers (`allow_process_session_cache == false`) never inherit process-global `DECAPOD_AGENT_ID` or elevate authority from an unauthenticated actor string. Authenticated calls strictly verify `session_password` against `(project_root, agent_id)` (refusing wrong/expired/cross-actor credentials with `INVALID_SESSION`); unauthenticated discovery requests degrade to `"unknown"` with zero authoring scope (`can_work = false`); `run_validation_in_process_for_library` and `finalize_workbranch_readiness` thread explicit request actors; and CLI RPC preserves explicit `DECAPOD_AGENT_ID` boundary translation.
- **Zero cross-worktree session shadowing & broker attribution bleed (`src/decapod/lib.rs`, `src/decapod/core/broker.rs`, `src/decapod/core/todo.rs`)**: `handle_session_acquire` checks `read_agent_session_with_governance_fallback` so linked worktree calls cannot shadow an active governance-root session; `handle_agent_registry_query` drops ambient `DECAPOD_AGENT_ID`/`DECAPOD_AGENT_PROVIDER`/`DECAPOD_SESSION_ID`/`DECAPOD_TASK_ID` fallback in native mode; and `DbBroker::with_caller_agent_id` pins explicit request identity into `BrokerEvent.caller_agent_id` for `todo.claim`, `todo.add`, and `store.upsert`.
- **Supervised validation-worker isolation & fail-closed embedded boundary (`src/decapod/lib.rs`, `src/decapod/core/validate.rs`)**: `build_validation_worker_command` scrubs `VALIDATION_WORKER_SCRUBBED_ENV_VARS` (`DECAPOD_AGENT_ID`, `DECAPOD_AGENT_PROVIDER`, `DECAPOD_SESSION_ID`, `DECAPOD_SESSION_PASSWORD`, `DECAPOD_TASK_ID`, `DECAPOD_CORRELATION_ID`, `DECAPOD_CAUSATION_ID`, `DECAPOD_IDEMPOTENCY_KEY`) before pinning explicit `DECAPOD_VALIDATE_ACTOR` and `DECAPOD_AGENT_ID` without passing session passwords to workers. `run_validation_worker_command` fails closed on missing `DECAPOD_VALIDATE_ACTOR` or conflicting `DECAPOD_AGENT_ID` (`VALIDATE_WORKER_ACTOR_MISMATCH`). Child worker dispatch with `allow_cli_worker_exec == false` fails closed with `VALIDATE_WORKER_UNSUPPORTED_PROFILE`, and in-flight worker cancellation terminates the child and reports `CANCELLED_UNCERTAIN_EFFECT`.

## Fail-closed workspace reclamation, identity pinning, Dactyl 0.25.0 privacy sanitization, and Propodus #299 custody safety (#2034, #2035, #2161)

- **Committed-base capacity authority (`src/decapod/core/workspace_capacity.rs`)**: `[workspace]` disk floors (`min_free_bytes`) and budgets are read strictly from `{base_commit}:.decapod/config.toml` via `history_git` so unaccepted candidate edits cannot weaken host capacity bounds.
- **Non-bypassable GC safety & privacy sanitization (`src/decapod/core/workspace_gc.rs`, `src/decapod/core/workspace_ledger.rs`)**: Directory identity `(dev, ino, created_nanos, xattr_nonce)` and non-symlink checks are re-verified under `WorkspaceLease` flock immediately before deletion. `--force` never bypasses directory identity, unregistered ownership (`LegacyUnverified`), active Local claims, active/pending/unresolved Cloud custody (`cloud_state_unresolved`), or unique unpublished work (dirty worktree/index in `workspace gc`, hidden index flags `ls-files -v`, dirty submodules, stashes, extra local refs/tags, reflog-only unique commits, and ignored non-reproducible assets including signing keys, offline models, `.decapod/data/`, and durable proof/evidence). Outbound `CleanupEffectReceipt` and Propodus `#299` `reclaim_summary` payloads are restricted to sanitized metadata with zero raw host paths, prompts, or secrets, and Cloud mode never creates or touches `.decapod/data/decapod.db`.
- **Fail-closed Linux OverlayFS mount-boundary enforcement (`src/decapod/core/workspace_gc/scratch_driver.rs`, `#2396`)**: `OverlayFsAwareLocalScratchDriver` never weakens mount-crossing protection. It only evaluates kernel mount identity on `target_os = "linux"` after `statfs` confirms `OVERLAYFS_SUPER_MAGIC`, fails closed whenever `statx` cannot return `STATX_MNT_ID_UNIQUE` or `STATX_MNT_ID`, verifies the exact kernel mount ID with `AT_SYMLINK_NOFOLLOW` across every path component, the `.dactyl-ownership.json` sidecar, every scanned subtree entry, and every file/directory immediately prior to deletion (refusing bind-mounted files, bind-mounted directories, same-filesystem bind mounts, and TOCTOU mount swaps), and preserves all `.git`, active-lock, symlink, traversal, ownership-tag, and durable-evidence refusals.
- **Authenticated standalone merge evidence**. Git registration alone supplies checkout identity. Removal also requires a Decapod lifecycle receipt or verified resource ledger record, no external authoring ownership, and an authenticated merge observation from the same source repository and exact candidate commit. GitHub reads have bounded time and fail closed on ambiguity or unavailable evidence.

## Strict separation of executing authority, human approval attribution, and exact-candidate admissibility (#2255, #2256)

- **Non-conflation of executing principal and `--actor` attribution (`src/decapod/plugins/policy.rs`, `tests/plugins/policy.rs`)**: `approve_action_as_with_expiry` authorizes and audits the SQLite `policy.approve` broker mutation strictly under the authenticated `executing_principal` (`caller` from `run_policy_cli_as`) against `policy.control` (`core` trust), while persisting `--actor <maintainer>` exclusively as human attribution in `approvals.actor`. Unprivileged callers remain rejected fail-closed even when supplying `--actor operator`, and core-trust operators can record human attribution (for example `--actor alexhraber`) without triggering false `policy.control` broker denials or polluting broker audit logs.
- **Preserved agent non-self-authorization boundary**: Human-authorization recovery guidance in `validation_rules.rs`, `recovery_plan.rs`, `policy.rs`, and embedded `docs/agent/*.md` explicitly surfaces the required core-trust operator identity context (`DECAPOD_AGENT_ID=operator`) separately from `--actor <maintainer>` and exact-candidate `(base, head, digests)` admissibility, while `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` error strings continue omitting `decapod govern policy approve` so autonomous agents are never steered toward self-approval.

## Fail-closed Cloud custody counter boundaries (#2235, Darkmatter #54)

- **Separate enforcement of native task version and custody fence counters (`src/decapod/core/cloud_workspace.rs`)**: Separating `native_task_version` (`task.version`) from `task_revision` (`fence.task_revision`) eliminates false `CLOUD_CUSTODY_DRIFT` lockouts on newly claimed and bound Cloud worktrees (`native_task_version = 2`, `task_revision = 1`) without relaxing any drift check:
  - Native task mutations (e.g., `hosted.version` advancing from `2` to `3`) still fail closed with `CLOUD_CUSTODY_DRIFT` before fence reuse in `custody_bind_or_reconcile` Case 2 and during `verify_live_cloud_authoring_binding`.
  - Stale, superseded, or mismatched custody fences (`task_revision` or `fencing_generation`) still fail closed via `custody_get` server validation and explicit receipt counter verification in both `custody_bind_or_reconcile` Case 2 and `verify_live_cloud_authoring_binding`.

## Legacy repository-contract bootstrap & Cloud routed-identity custody boundaries (#2231, #2037)

- **Strict anti-downgrade & independent approval on legacy bootstrap (`src/decapod/core/repository_profile.rs`)**: Legacy bootstrap never auto-approves, never permits candidate self-authorization, rejects `canonical_local_target = true`, rejects dropped or modified accepted proof commands or `required = false`, rejects stale `reviewed_commands_digest`, rejects missing execution or source-coverage entries, and binds the approval `transition_id` to `(accepted_base_sha, candidate_head_sha, accepted_sources_digest, candidate_sources_digest, legacy_accepted_commands_digest, candidate_commands_digest)` so replayed, expired, untrusted, or stale approvals fail closed.
- **No DPoP bypass or cross-UUID project substitution (`src/decapod/core/cloud_workspace.rs`, `src/decapod/core/container_signer.rs`, `src/decapod/plugins/container.rs`, `src/decapod/core/cloud_client.rs`)**: `run_with_hosted_todo_store` preserves sender-constrained DPoP request signing via `dactyl-db` without weakening preflight enforcement. Two distinct, syntactically valid UUID-routed projects cannot exchange authoring custody, device signer scope, or container relay authority: `verify_live_cloud_authoring_binding` enforces `record.repository == identity`, `routed == record.project_id`, and non-empty `hosted.repo_id == routed`; `verify_container_relay_authoring` and `HostCloudRelayHandler::validate_request_scope` reject mismatched, forged, or omitted `repository`/`project_id` bindings before reaching the executor; `LiveHostCloudRelayExecutor` verifies live `routed == expected_project_id`; `ContainerSignerPolicy` binds `allowed_repository` and `DeviceKeyStore` strictly to the single routed `project_id`; and `cloud_client` refuses cross-scope device-key fallback or mixing.

## Headless credential confinement and forge-independent delivery trust boundaries (#2216)

- **Zero plaintext secret leakage and fail-closed headless authentication**:
  - `session acquire --password-file <path>` and `session renew --rotate --password-file <path>` create a sibling temporary file with `OpenOptionsExt::mode(0o600)` on Unix before atomic `rename`, avoiding TOCTOU permission exposure and suppressing plaintext secrets from stdout, stderr, and JSON output.
  - `--password-stdin` enforces bounded reads (`MAX_SESSION_PASSWORD_BYTES = 4096`), UTF-8 validity, non-empty content, and NUL rejection without echoing secrets. RPC rejects session secret fields passed on CLI `--params` argv so secrets never enter process tables.
  - `DECAPOD_SESSION_NO_AUTO_ACQUIRE=1` (and `session.renew` unconditionally) prevents silent auto-acquisition from clobbering concurrent workers' on-disk session files or inventing authority on missing, expired, or revoked credentials.
- **Accepted-base boundary for bare/non-GitHub delivery endpoints**:
  - Local bare Git delivery remotes require explicit accepted base policy (`repo.allow_local_git_delivery_remote = true` and matching `repo.delivery_remote_url` on both accepted base and candidate under `repo.pr-readiness.v1` local proof) and verified bare repository identity (`git rev-parse --is-bare-repository == true` and distinct from the main repository parent checkout); candidate-only opt-in fails closed with `LOCAL_DELIVERY_REMOTE_POLICY_UNACCEPTED`, and unconfigured local/bare remotes fail closed with `READINESS_REPOSITORY_MISSING`.
  - Pure-Git remote readback (`read_git_remote_ref_line`) enables only the single transport protocol required (`protocol.allow=never` plus exact `https`/`http`/`ssh`, or `file` strictly for explicitly accepted bare local delivery remotes) and never claims `forge_admitted = true`, `pr_verified = true`, or branch-protection enforcement without independently observed forge evidence.
  - Diverged or unmediated remote refs fail closed (`REMOTE_REF_MISMATCH` / `REMOTE_BRANCH_DIVERGED`) without force-pushing, and upstream base movement invalidates readiness (`STALE_ACCEPTED_BASE`).

## Managed resource claim diagnostics

The named resource preflight uses the current Cloud repository context.
An occupied result stops the claim before write. A later mutation still
requires live native authorization and current resource admission.

## Independent qualification of composed concurrency safety invariants (#2174)

- **Five independently checked invariants (`tests/concurrency_state_machine_2174.rs`)**: Verifies `NoAcknowledgedLoss` (acknowledged effects and retained evidence survive within declared retention windows), `NoDuplicateEffect` (logical `request_id` deduplication rejects mutated payloads with `BROKER_DEDUPE_PAYLOAD_MISMATCH` and prevents second execution after ack loss or finite dedupe eviction), `FencedCustody` (superseded or revoked generations fail closed at the actual mutation boundary while read-only historical receipt inspection grants zero write authority), `SafeReclamation` (rechecking generation, custody, live dependencies, uncertain effects, and directory inode identity at the effect boundary while preserving `git clone --no-local` isolation), and `ConditionalLiveness` (progress after transient service/dependency recovery under bounded fair reconciliation).
- **Mandatory negative controls**: Four broken protocol variants (`ToctouPlanTimeGc`, `BlindRetryAfterAckLoss`, `StaleFenceBypass`, `OverConservativeLivenessDeadlock`) prove the checker independently detects composed races missed by isolated single-step tests and produces deterministic replayable traces.

## Bounded memory and fail-closed blob streaming (`native_proof`)

Every stage of `prepare_snapshot()` in `src/decapod/core/native_proof/snapshot.rs`
(source material hashing, staged sensitivity scan, staged blob import, working-tree
copy, and final detached verification) processes file and blob bytes in bounded
64 KiB chunks. `SecretStreamScanner` retains a 256-byte tail overlap across chunks
so secret signatures split across chunk boundaries are still rejected.
`bounded_stream_stdout` requires true `StreamDrain::Eof` before completing,
`prepare_snapshot()` flushes staged files, deletes temporary staged output on any
stream/scan/write error, and checks `git hash-object` OID equality against the
frozen index entry so truncated or failing `git cat-file blob` streams fail closed
without leaving partial files in the snapshot.

## Fail-Closed Backend Boundary and Historical SQLite Custody During Cloud Cutover (#2176)

- **Zero silent SQLite fallback and non-destructive preservation**: When a cutover worktree or committed base branch selects `backend = "cloud"`, hosted custody binding, workspace lifecycle reservation, authoring checks, `todo` commands, and `run_validation` never open, mutate, overwrite, or delete a pre-existing `main_root/.decapod/data/decapod.db`. Historical SQLite files remain preserved untouched until an explicit migration or archival decision is executed.
- **Non-cutover Local fail-closed refusal**: `BackendSelection::route` continues rejecting remote datastore routes on Local repositories, `resolve_cloud_config_root` only activates Cloud config when the checkout explicitly declares `backend = "cloud"`, `committed_ref_is_cloud_project` requires exact committed `<base_ref>:.decapod/config.toml` verification, and governed SQLite maintenance continues enforcing `BACKEND_MISMATCH` on Cloud checkouts.

## Exact review readback (#2054)

The review observation binds GitHub's reported decision to the existing PR
identity, head and accepted base. It is read-only. Merge and publication
continue to require their independent live authorization checks.

## Nested checkout admission (#2122)

The nearest Git marker bounds checkout discovery. An unreadable marker
does not fall through to an enclosing checkout. The root identified for
the invocation still requires active task ownership and a registered
authoring binding before protected commands run.

## Independent verification of checkpoint trailers (#2057)

The controller verifies each trailer against immutable Git objects and current
workstream history. Missing, stale, duplicate, and mismatched trailers fail
history verification. The trailer records checkpoint material, while execution
proof and protected-ref approval retain their existing gates.

## Committed policy controls worktree headroom (#2035)

The new-worktree check reads `workspace.min_free_bytes` from the exact Git
base used for the checkout. An uncommitted configuration edit has no effect
on this decision. Registered worktree reuse preserves the existing checkout.

## End-to-end security readiness, anti-downgrade, and causal witness enforcement (#2145, #2031, #2032, #1964)

- **Candidate policy protection (`check_security_policy_candidate_downgrade`, `validate_security_config`)**: Candidate `.decapod/config.toml` changes cannot weaken accepted `security.enforcement_profile`, disable `security.require_causal_witness` or `security.require_forge_protection`, remove `security.required_action_classes`, widen `security.allowed_egress_hosts` or `security.allowed_write_subpaths`, weaken `custody.isolation`, remove `governance.protected_paths` or `governance.approval_categories`, or add `governance.rbac.validation_bypass_roles`.
- **Mandatory causal witness verification (`verify_security_readiness_for_candidate`)**: Under accepted `host_mediated` or `oci_confined`, every authored candidate file outside kernel-generated control-plane projections must match a verified, reconciled authoritative `ActionEffectReceipt` + `KernelExecutionWitness` (`recompute_witness_digest` verified) meeting minimum qualification (`observed_host_mediated` or `observed_oci_isolation`) at exact current SHA-256; unmediated edits, post-witness disk tampering, unreconciled execution claims, and unremediated adverse receipts fail `decapod validate` and `workspace publish` even when downstream source checks pass.
- **Dactyl `0.23.0` compatibility (`tests/release_dependency_policy.rs`)**: Pins official registry `dactyl-db = "=0.23.0"` (checksum `0ee3db703c328308dea40f9907452187c07b7fe33d8c732e644544deb3cf9628`) while preserving `quinn-proto >= 0.11.19`, `quinn-udp >= 0.5.16`, and `rustix >= 1.1.6` floors.

## Recorded custody for historical completion (#2065, #2142)

The historical completion grant admits the original task's time-only lease
expiry using an internally loaded validation record. Repository and delegation
policy, actor authentication, task and generation matching, and current
transactional verification remain required.

Advisory historical-repair guidance (`src/decapod/core/validation_history.rs::latest_candidate_for_task`,
`src/decapod/plugins/verify.rs::missing_artifacts_remediation`, and
`src/decapod/core/validate.rs::validate_plan_governed_execution_gate`) enforces
the same fail-closed custody replay (`todo::check_validation_binding_on_conn`
with `allow_lifecycle_progress = true`) and non-target-scoped full record
filtering before recommending `decapod todo done <id> --validated --commit <sha>`.
Interrupted custody chains (including same-generation `todo.session.cleanup` and
`todo.claim` reacquisition), target-scoped records, and foreign-task receipts
cannot be surfaced or reused; intact post-completion release remains recoverable
strictly for the verified task without mutating unrelated tasks or journal history.

# Security

# Security

## Section 12 Host Integration, Caller Isolation, and Privacy Boundaries (#875, #1277, #1095, #880, #1888)

- **Harness packaging isolation (`src/decapod/core/agent_interop/registry.rs`)**: `install_harness_package` and `remove_harness_package` refuse symlink targets (`symlink_metadata`), verify version skew (`version_skew`), preserve unrelated user MCP/hook entries via `decapodManaged = true` tagging, and construct harness config directory literals safely without bypassing repository namespace gates.
- **Per-caller Rust/N-API isolation (`src/decapod/lib.rs`, `bindings/typescript/native/src/lib.rs`)**: `execute_library_rpc` requires an explicit non-empty `agent_id`, keeps `allow_process_session_cache = false` so concurrent in-process callers cannot share `SESSION_P_VAL` or mutate process-wide CWD/env state, enforces `RPC_OPS` membership and `session_required` / worktree isolation gates identically to the CLI, and polls `AtomicBool` cancellation without terminating the host process.
- **Pi lifecycle enforcement (`packages/pi-decapod/src/index.ts`)**: `registerPiDecapodHooks` runs prompt safety `evalPrompt` on `input`, injects governed context on `before_agent_start`, and denies protected-branch writes in `tool_call` before tool execution.
- **Empirical telemetry & credential restraint (`#1095`, `#880`, `#1888`)**: Paired Antigravity study artifacts under `docs/research/host-outcome-pilot/` remain local-only redacted summaries (no raw transcripts, no secret scraping, no default uploads, and `reviewed_active_human_minutes = null` rather than fabricated human-attention claims); unauthenticated/quota-limited hosts (`claude` `loggedIn: false`, `codex-cli` usage limit, `opencode` unauthenticated) fail closed cleanly without credential harvesting.

## Source-CI executor mode & stale accepted-base reconciliation boundaries

- **Executor definition vs. carrier Git mode boundary (`src/decapod/core/validation_runtime/executor_contract.rs`)**: `is_valid_definition_entry` admits `100755 blob ` strictly for `.sh` paths in `profile::definition_files()`, while non-`.sh` definitions, `assets/tools/source_ci_custody.rs` protocol markers, and `verify_carrier_modes` strictly require `100644 blob `, rejecting symlinks (`120000`), arbitrary modes, and unauthorized byte mutations.
- **Stale accepted-base inventory reconciliation boundary (`src/decapod/core/repository_profile.rs`)**: `qualifies_stale_accepted_base_inventory_reconciliation` admits `repo.pr-readiness.v1` transitions with a stale `accepted_base` `reviewed_sources_digest` only when `base_oid != head_oid`, `commands_preserved && candidate.reviewed_commands_digest == accepted.reviewed_commands_digest`, both `base_tree.inventory.digest()` and `head_tree.inventory.digest()` equal `candidate_sources_digest`, and `compute_inventory_diff_paths(&base_tree, &head_tree)` is empty, failing closed on any candidate modification to workflows, scripts, manifests, Git file modes, or proof commands.
- **Selective shard-status effective context boundary (`src/decapod/core/validation_runtime/snapshot/source_policy.rs`)**: `verify_non_integration_effective_context` enforces exact 7-key binding (`SOURCE_CI_*` plus `CUSTODY_PREPARE_RESULT="success"` and `CUSTODY_WORKER_RESULT="success"`) strictly for `selective-core-status` and `selective-cli-status`, while all other non-integration checks remain locked to the exact 5 `SOURCE_CI_*` keys.

## Fail-closed proof-reference boundary for `repo.pr-readiness.v1` transitions (`#1949`)

- **Conservative reference, ecosystem coupling & unreadable-blob fail-closed guards (`src/decapod/core/repository_profile.rs`)**:
  - `qualifies_non_proof_source_inventory_transition` never waives `accepted_commands`, `accepted_contract` (including `reviewed_commands_digest`, `executions`, `source_coverage`, `targets`), workflows, build-system inputs (`Makefile`, `Justfile`, `CMakeLists.txt`, Bazel, Nix, `rust-toolchain*`, `tox.ini`), or `catalog_source_paths()`.
  - `collect_proof_relevant_blobs` performs a bounded BFS over `accepted_base_sha` seeded by all non-exempt or contract-referenced files, failing closed (`None`) on non-UTF-8 / oversized blobs and propagating exact path matches, directory globs (`dir/*`, `dir/**`), directory token matches, `same_dir_helper_referenced_in_text`, and `ecosystem_is_coupled_to_text` (`Rust`, `Node`, `Python`, `Go`, `Container`) across multi-hop helper and manifest chains.
- **No agent privilege elevation or manual CLI dead-end**: `decapod.policy.accepted_repository_contract` retains `OverrideEligibility::NonOverridable`, `autonomous_remediation_permitted = false`, and `human_authorization_required = true` when proof-relevant inputs or command contracts change, shifting `agent_guidance.owner` to `"human"` and directing PR review or cryptographic/Cloud approval envs without weakening RBAC/policy gates or prompting humans for manual `decapod govern policy approve` commands.

## Dactyl `0.19.1` dependency security & transitive floor enforcement (`#1943`, `#1944`)

- **Zero-advisory lockfile reconciliation (`dactyl-db 0.19.1`)**: Upgrades `dactyl-db` to `0.19.1` while asserting `quinn-proto >= 0.11.19`, `quinn-udp >= 0.5.16` (RUSTSEC-2026-0538), and `rustix >= 1.1.6` (RUSTSEC-2026-0486) across all `Cargo.lock` entries (including inactive feature edges) and `cargo audit` zero-vulnerability gates.

## Diagnostic telemetry privacy, redaction, and non-authority invariants (`src/decapod/core/telemetry.rs`, `#1095`, `#1944`)

- **Strict non-authority**: `DiagnosticTelemetryReport` sets `read_only = true`, `authoritative = false`, `can_grant_authority = false`, and `diagnostic_only = true`; telemetry counters, quantiles, and freshness summaries never authorize validation, completion, or publication.
- **Fail-closed identifier suppression & per-instance salted anonymization**: Hashing an identifier does not exempt its observation, retention, or correlation from authorization requirements. `TelemetryRetentionPolicy::allow_identifier_observation` defaults to `false`, dropping caller-supplied `repo_identifier` values (`repo_digest = None`) and skipping workspace directory name reads in `collect_workspace_diagnostic_telemetry` and `aggregate_telemetry_samples`. Even when explicitly authorized (`allow_identifier_observation = true`), `TelemetryRingBuffer` computes `anonymize_identifier_with_salt` using a fresh per-instance 32-byte CSPRNG `ephemeral_salt` (`decapod.telemetry.anon.v2:`), preventing deterministic cross-session fingerprinting or static-salt correlation under Trust Invariant #2 (`No identity fingerprinting`).
- **Negative text redaction**: `sanitize_telemetry_text` layers over `core::trace::redact_string` to strip multi-line blobs, prompts/raw evidence (`prompt`, `system_prompt`, `user_prompt`, `raw_evidence`, `transcript`, `stdout`, `stderr`, `diff --git`), filesystem paths, URLs, email addresses, key-value tenant/customer/repo tags, and `owner/repo` slugs, bounding label length to `64` bytes.
- **Cardinality & retention bounds**: `TelemetryRetentionPolicy::clamped` enforces hard ceilings (`512` samples, `32` distinct stages, `128` time buckets, `7`-day retention) to prevent unbounded memory or label-cardinality exhaustion.

## Ecosystem Permanent Trust & Egress Gate (#1944, #1933)

- **Trust & Egress Policy Contract (`docs/trust-and-egress-inventory.md`, `src/decapod/core/trust_egress.rs`)**:
  - Establishes permanent trust enforcement across nine invariants: `Identity sovereignty`, `No identity fingerprinting`, `Credential isolation`, `Consent persistence`, `Effective revocation`, `Relay transparency`, `Distribution integrity`, `Privacy contract integrity`, and `Incident accountability`.
  - Enforces a zero default outbound network egress baseline for Decapod CLI core initialization, idle state, session acquisition, capabilities inspection, todo workflows, RPC dispatch, and pre-build validation (`decapod validate --pre-build`): `decapod session acquire` (`src/decapod/lib.rs`) only runs crates.io update checks when `project_config.repo.session_auto_update` is explicitly `true`, and `generate_capabilities()` (`src/decapod/core/rpc.rs`) only queries crates.io when `DECAPOD_CHECK_LATEST=1` is explicitly set.
  - Strictly isolates local observability projections (`ExecutionTelemetryProjection` in `src/decapod/core/observability_projections/telemetry.rs`, `read_only = true`, `authoritative = false`, no default upload) as local-only diagnostics; outbound transmission of derived or hashed machine/credential identifiers is prohibited under the `No identity fingerprinting` rule.
  - Evaluates and enforces persisted consent and immediate revocation via `trust_egress::ConsentRevocationState` loading `<repo>/.decapod/config.toml` via `DecapodProjectConfig::load` (`backend` and `repo.session_auto_update`), so revoking optional egress stops outbound traffic, clears queued outbound state immediately, and remains halted across schema/state reloads and process restarts.
  - Enforces declared HTTPS/loopback allowlisting (`trust_egress::validate_egress_url`) with strict host/port validation across runtime outbound URL boundaries (`CurlTransport::request_with_diagnostics` in `src/decapod/core/propodus.rs`, `Context::curl` in `src/decapod/core/derived_release_driver.rs`, `get_latest_version` in `src/decapod/core/rpc.rs`, `fetch_latest_crates_version` in `src/decapod/lib.rs`, and `diagnostic_read_pr` URL construction in `src/decapod/core/workspace_publication.rs`).
  - Rejects credential/secret ingestion or leakage (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `STRIPE_SECRET_KEY`, `GITHUB_TOKEN`, Codex CLI `auth.json`, `~/.claude.json`, `~/.config/gh/hosts.yml`), undeclared outbound hosts, and non-HTTPS remotes via `tests/trust_egress_gate.rs` (including negative-control counter-tests and static inventory completeness verification).

## Dependency security audit remediation (`quinn-udp` RUSTSEC-2026-0538 & `rustix` RUSTSEC-2026-0486, #1943)

- **Lockfile-only minimal remediation (`Cargo.lock`, `MODULE.bazel.lock`)**:
  - Updated transitive `quinn-udp` from `0.5.14` to `0.5.16` (`>=0.5.16, <0.6.0`, resolving [RUSTSEC-2026-0538](https://rustsec.org/advisories/RUSTSEC-2026-0538)) and `rustix` from `1.1.4` to `1.1.6` (`>=1.1.6`, resolving [RUSTSEC-2026-0486](https://rustsec.org/advisories/RUSTSEC-2026-0486)) without relaxing or suppressing any `cargo audit` checks.
  - Verified `quinn-udp` is an inactive optional dependency of `reqwest 0.12.28` (`http3` feature disabled in `dactyl-db 0.19.0` / `decapod`) while keeping `Cargo.lock` and Bazel `MODULE.bazel.lock` (`//:cargo_inputs_policy`) clean (`cargo audit`: 0 vulnerabilities, 0 warnings).
  - `tests/release_dependency_policy.rs::locked_quinn_udp_and_rustix_preserve_patched_floors_including_inactive_entries` enforces the patched floors across future lockfile updates while preserving `dactyl-db = "=0.19.0"`.

## Wave 7 compaction, delegated RBAC generation checks, knowledge attestation, and TypeScript/Pi trust boundaries (#1630, #1568, #657, #1277, #1711)

- **Fail-closed compaction & explicit-only page reclamation (`src/decapod/core/storage_compaction.rs`)**:
  - `compact_datastore_lossless` refuses `backend = "cloud"` (`DATA_COMPACT_CLOUD_UNSUPPORTED`) rather than touching local SQLite, runs zero mutations under `--dry-run`, executes `VACUUM` strictly when `--reclaim-pages` is explicitly requested, and aborts/rolls back if pre/post logical event count or SHA-256 digests diverge.
- **Ambiguity refusal & Propodus `037` delegated grant revocation/generation checks (`src/decapod/cli.rs`, `src/decapod/core/db_maintenance.rs`)**:
  - Configuring multiple maintenance policy tables (`[governance.db_maintenance]`, `[maintenance]`, `[agent_maintenance]`) fails closed with `AMBIGUOUS_MAINTENANCE_POLICY`.
  - `evaluate_cloud_capability_with_delegated_grant` fails closed on missing server grant (`CLOUD_DELEGATED_GRANT_REQUIRED`), cross-repository mismatch (`CROSS_REPO_AUTHORITY_DENIED`), revocation (`CLOUD_DELEGATED_GRANT_REVOKED`), expiry (`CLOUD_DELEGATED_GRANT_EXPIRED`), zero or mismatched `revocation_generation`/`policy_generation`/`session_generation` (`CLOUD_DELEGATED_GRANT_GENERATION_STALE`), or operations outside the monotonically narrowed grant (`CLOUD_DELEGATED_OPERATION_NOT_GRANTED`).
- **Knowledge provenance integrity & anti-self-promotion (`src/decapod/plugins/knowledge.rs`)**:
  - Write-time `knowledge.write_attestation` events bind repository-relative `file:` digests without widening advisory records into binding policy (`authority = "advisory_below_current_intent_and_policy"`). Superseded bodies never enter operative context; `hurt` outcome feedback surfaces visible caution without allowing `helped` counts to bypass the procedural promotion firewall.
- **TypeScript/Pi & Darkmatter containment (`bindings/typescript/src/index.ts`, `packages/pi-decapod/src/index.ts`)**:
  - `@decapodlabs/decapod-client` keeps per-client isolated env/cwd with zero `process.exit` calls and explicitly reports `cli_process` fallback rather than silently claiming native N-API loading; `validateDarkmatterSnapshot` rejects `read_only != true`, `mutation_endpoints_exposed != false`, `ui_generated_proof_allowed != false`, `..`/absolute path escapes, and non-`sha256:` evidence digests.
  - `@decapodlabs/pi-decapod` refuses autonomous mutation, resume, and completion settlement while a Decision Gate or unresolved conflict is open or repository proof is unverified, and labels unobserved direct host writes `outside_native_enforcement`.

## DPoP sender-constrained gateway custody, container signer isolation & `dactyl-db 0.19.0` fail-closed boundaries (#1878)

- **Sidecar DPoP session binding & fail-closed revocation (`src/decapod/core/cloud_session.rs`, `src/decapod/core/cloud_client.rs`)**:
  `device_session.json` shares the checkout's `SessionStore` binding and atomic private-file permissions; copying a device session across different `(origin, repository, checkout)` bindings fails closed. Refresh reuse (`refresh_reuse_detected`), `device_revoked`, `device_key_expired`, and `record_rejected_credential` clear the sidecar device session without falling back to SQLite or downgrading to unsigned Bearer in strict `DECAPOD_CLOUD_AUTH_SCHEME=dpop` mode. `cloud_client::revoke` separates DPoP-signed `action=logout` (using the active `dpc_at_` sidecar + enrolled device signer) from human-bearer management revocation (`revoke_all` / `revoke_key`).
- **Container signer boundary (`src/decapod/core/container_signer.rs`)**:
  Admits `/cloud-control` alongside `/cloud-query` and `/cloud-batch` via the host-mounted Unix domain socket so containerized workspaces sign operational Cloud control RPCs without ever receiving private key bytes or raw credentials, while explicitly denying all six new `dactyl-db 0.19.0` human-bearer admin operations (`/repository-enroll`, `/resource-limits`, `/org-admins`, `/org-recovery`, `/policy-templates`, `/org-upgrades`) as well as `/device-*` and `/billing-*`.
- **Direct wire error-code forwarding, strict URL validation & privacy (`dactyl-db 0.19.0`, `cloud_client.rs`, `cloud_admin.rs`)**:
  Upgrading to `dactyl-db 0.19.0` closes the prior `0.18.0` gap by directly forwarding allowlisted HTTP error codes (`mfa_step_up_required`, `custody_conflict`, `owner_protected`, `member_not_found`, `invitation_expired`, `invitation_not_found`, `project_not_found`, `seat_revoked`, `grant_revoked`, `grant_expired`, `scope_denied`, `dpop_aud_mismatch`, `version_conflict`, `idempotency_conflict`, `idempotency_in_progress`, `transaction_aborted`) and validating origin-bound `EffectProvenance` headers. `enroll_repository` validates returned `checkout_url`/`enrollment_url`/`portal_url` via `validate_https_portal_url`, `local_status` never leaks physical origin URLs, and `DECAPOD_CLOUD_FIRST_PARTY_ORIGIN=1` remains explicit opt-in until custom-domain cutover is verified.

## Read-only observability containment, redaction, and authenticated HTTP transport hardening (#874, #1719, #1720, #1728, #1732)

- **Repository containment & adversarial file defense (`src/decapod/core/observability_projections/snapshot.rs`, `specs.rs`)**:
  - `validate_repo_bounded_path` rejects absolute paths, `..` traversal, NUL bytes, and symlinks at every ancestor and leaf component (`SYMLINK_BOUNDARY_VIOLATION`), and opens regular files with `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC` on Unix.
  - `is_secret_sensitive_path` blocks `.git/*`, `.decapod/managed/sessions/*`, `.env*`, `*.pem`, `*.key`, `id_rsa`, `credentials*`, and similar sensitive paths (`SECRET_PATH_DENIED`); `read_source_anchor` rejects binary files, enforces hard byte ceilings, redacts secret patterns and absolute paths, and post-checks file hashes for concurrent edits.
  - `inspect_spec_text_security` flags control characters, prompt-injection markers, and embedded secrets in untrusted spec prose without mutating files.
- **Provenance redaction & cross-scope isolation (`src/decapod/core/observability_projections/provenance.rs`)**:
  - Strips `raw_prompt`, `user_prompt`, `system_prompt`, `thinking`, `chain_of_thought`, `private_reasoning`, `api_key`, `token`, `password`, `authorization`, and related keys before emitting consultation metadata, preserves `agent_reported` vs `trusted_host` origin trust (preventing consultations from self-authenticating human prompts), and rejects mismatched repository scope (`CROSS_SCOPE_DENIED`).
- **Transport authentication, replay binding, and mutation refusal (`src/decapod/core/http_transport.rs`, `src/decapod/core/observability_projections/server.rs`, `src/decapod/lib.rs`)**:
  - Constant-time Bearer verification (`verify_bearer_token`) over SHA-256 digests and exact byte slices; `--token-stdin` avoids leaking credentials into process argv; loopback-only default binding fails closed on non-loopback addresses without `--allow-remote`.
  - Rejects foreign `Origin` (`403 forbidden_origin`) and non-loopback `Host` (`403 forbidden_host`) headers, cross-tenant (`403 cross_tenant_denied`), cross-repository (`403 cross_repo_denied`), and revoked token IDs (`401 token_revoked`), and enforces read-only credentials cannot execute any mutating operation (`403 read_only_enforced` / `405 method_not_allowed`).
  - Fixes `#874` idempotency confusion by binding `Idempotency-Key` to the SHA-256 digest of method, path, query, RPC op, raw body bytes, repository context, caller/session/tenant/repo headers, and hashed token, capping replay storage by both entry count and byte weight (`503` on capacity exhaustion within window), preventing blind replay of uncertain outcomes (`409 unknown_outcome_reconcile_required`), and executing child RPC through Unix process-group `bounded_capture_with_stdin` so stalled or oversized children are killed and reaped within bounds.

## Maintenance RBAC boundaries, non-destructive legacy recovery, read-only analysis isolation, and non-forced publish guards (#1568, #1657, #1279, #1071, #1064, #1047)

- **Maintenance capability scoping & conflict rejection (`src/decapod/core/db_maintenance.rs`)**: `db.wal.checkpoint` is excluded from `DEFAULT_SAFE_ALLOWLIST`, requires explicit opt-in from canonical main-repository config, executes `PRAGMA wal_checkpoint(PASSIVE)` on Dactyl's write path (`Connection::execute`) with a 5000ms ceiling (never `TRUNCATE`/`RESTART` or sidecar deletion, preserving Dactyl's `sqlite3_stmt_readonly` read guard), and refuses dual `[governance.db_maintenance]` + `[maintenance]` declarations (`AMBIGUOUS_MAINTENANCE_POLICY`). Worktree backend tampering continues failing closed with `BACKEND_MISMATCH`; Cloud backends remain denied (`CLOUD_PRINCIPAL_UNVERIFIED`) pending Propodus `#88`.
- **Fail-closed legacy TODO recovery (`src/decapod/core/legacy_todo_recovery.rs`)**: Live `todo.db` is never opened directly by SQLite; exports refuse overwriting existing files (`create_new(true)` with private permissions); `--import-missing` refuses any conflicting task ID (`LEGACY_TODO_CONFLICT_BLOCKED`) and archives original bytes before transactional journaled insertion; `--quarantine` never touches `decapod.db`; both require canonical `todo.legacy.reconcile` RBAC and active local session authentication.
- **Zero-mutation read-only analysis & hostile input containment (`src/decapod/core/analyze.rs`)**: Dispatched before store/session/lock code so `.decapod/data/decapod.db` SHA-256 and Git status remain byte-identical. Never follows symlinks, excludes sensitive files (`.env*`, `id_rsa`, `*.pem`, `*.key`, credentials) without reading them, scans untrusted instruction files with `agent_eval::evaluate_prompt` without executing repository code or hooks, and redacts all output via `core::trace::redact`.
- **Non-forced publication & pre-build non-substitution (`src/decapod/core/workspace.rs`, `src/decapod/core/pre_build_validate.rs`)**: `workspace publish` rejects `--branch`/`--pr` mismatches, mixed implementation diffs under `--mode governance-only`, and diverged remote heads (`REMOTE_BRANCH_DIVERGED` decision gate — never force-pushes). `validate --pre-build` performs zero writes and unconditionally reports `publication_ready = false` and `proof_ready = false`.

## Multi-tenant Cloud isolation and non-overridable organization policy enforcement (#1895, #877)

- **Tenant & seat isolation without SQLite fallback (`#1895`)**: Cloud sessions remain bound to explicit `(origin, repository, project/org)` context and verified server access. Decapod never receives backend DB names, URLs, or credentials, fails closed on cross-org/stale scopes, seat revocation, paid-seat absence (`#215`), cross-repo `operation_id` replay, or network cuts, and never initializes or modifies `.decapod/data/decapod.db` as a fallback.
- **Overlay integrity, non-weakening, and private-policy redaction (`#877`)**: `src/decapod/core/org_overlay.rs` verifies Ed25519 signatures via `ring::signature::ED25519` and SHA-256 digests, marking invalid bundles `OverlayTrustState::Tampered` and rejecting stale or conflicting overlays fail-closed. `.decapod/OVERRIDE.md` cannot override `non_overridable` controls (`ORG_OVERLAY_NON_OVERRIDABLE_CONFLICT`) or weaken `extend_only` controls (`ORG_OVERLAY_EXTEND_ONLY_WEAKENING_REJECTED`). Candidate config downgrades against accepted HEAD are blocked during validation (`ORG_OVERLAY_POLICY_DOWNGRADE` in `src/decapod/core/validate.rs`), and `organization_private` directive text is omitted from portable context bundles with fail-closed validation (`ORG_OVERLAY_PRIVATE_LEAK_REJECTED` in `src/decapod/core/context_bundle.rs`).

## Decapod Cloud admin secret custody, URL validation, and SQLite isolation (#1896, #1836, #1835, #1877)

- **Zero secret leakage & volatile zeroization (`src/decapod/core/cloud_admin.rs::RedactedSecret`)**:
  `RedactedSecret` trims trailing `\r\n`, rejects empty/whitespace-only or `> 4096`-byte inputs without echoing values, prints `[REDACTED]` in `Debug`/`Display`, omits `Serialize`, and overwrites heap buffers via `cloud_dpop::zeroize_bytes` on drop. `redact_url_fragment` and `redact_json_value` scrub secret fields (`*secret*`, `*token*`, `*password*`, `*credential*`, `authorization`, `apikey`) and `#...` fragments from errors, stderr warnings, and RPC trace/receipt records.
- **Stdin-only secret transport (`cli.rs`, `lib.rs::parse_rpc_request`)**:
  `CloudInvitesCommand::Accept` and `CloudIdentityCommand::ConfirmLink` define only `--secret-stdin` (no secret argv flags exist on CLI). `reject_argv_cloud_admin_secrets` blocks secrets passed via `decapod rpc --op cloud.{invites,identity} --params` CLI arguments before dispatch or tracing, requiring `decapod rpc --stdin`.
- **Strict HTTPS billing portal & invitation URL checks (`validate_https_portal_url`, `validate_https_url_basic`)**:
  `billing portal` enforces explicit `https://` scheme, valid DNS/IPv6 authority, and absence of control/whitespace characters, `@` userinfo, `#` fragments, and credential query keys (`token`, `access_token`, `refresh_token`, `id_token`, `secret`, `client_secret`, `invitation_secret`, `stepup_secret`, `session_secret`, `password`, `pwd`, `api_key`, `apikey`, `private_key`, `bearer`, `auth`, `signature`). `invites create` and `identity prepare-link` validate returned `invitation_url` / authorization URLs as valid `https://` origins without userinfo while redacting fragments on rejection.
- **Single-send uncertain outcome containment & zero SQLite touch**:
  `cloud_admin::account_call` never automatically replays failed mutations; post-send `MutationOutcome::Uncertain` / transport/timeout/unavailable errors on mutating calls emit `CloudAuthStatus::OutcomeUnknown`. Early CLI (`Command::Cloud`) and RPC (`run_cloud_admin_rpc`) paths bypass SQLite startup and local `.decapod/data/decapod.db` / `todo.db` creation. Gap noted: under `dactyl-db 0.18.0`, HTTP 403 error codes outside Dactyl's `public_error_code` allowlist (`mfa_step_up_required` vs `admin_required`) rely on `bearer_aal2_claim` inspection for disambiguation until Dactyl `0.19.0` forwards those explicit codes.

## Effective operation grant anti-widening and TOCTOU invariants (#1905, #1893)

- **Strict monotonic narrowing & denial precedence (`src/decapod/core/effective_grant.rs`)**:
  `EffectiveOperationGrant` never widens past the accepted repository policy (`resolve_repository_policy`), server-verified Cloud scope (`VerifiedCloudScope`), actor trust floor (`required_trust_for_operation`), or parent delegation limits. Explicit denials (`denials`, `denied_operations`, `denied_resources`) compose by union, allowances compose by exact order-independent intersection, budgets compose by `min`, and delegation depth decrements across every parent->child edge.
- **Anti-spoofing & non-self-authorization (`evaluate_effective_grant`, `detect_candidate_policy_widening`)**:
  Rejects `"unknown"`/blank actors (`ActorSpoofingRejected`), copied parent grant references (`CopiedParentGrantRejected`), unrecognized/non-live approval tokens (`ForgedOrUnknownApproval`), `PlanState::Approved` substitution (`PlanApprovalNotAuthorization`), trust-insufficient actors (`TrustLevelInsufficient`), and candidate-branch `.decapod/config.toml` weakening (`CandidatePolicyWideningRejected`).
- **Prestate binding, lease expiry & cumulative sibling capacity**:
  Binds grants via `GrantPrestateBinding` (`repo_fingerprint`, `accepted_base_oid`, `head_oid`, `policy_revision`, `working_tree_digest`, `task_revision`, `lease_generation`, `lease_expires_at`, `session_id`, `harness_id`) so state drift, lease expiry, or harness/session changes invalidate old grants (`GrantDecision::Stale`). Atomic SQLite transactions in `reserve_delegation_budget_on_conn` prevent concurrent or sequential sibling subtasks from exceeding parent cumulative capacity (`CUMULATIVE_DELEGATION_BUDGET_EXCEEDED`), and `Consumed` reservations remain counted after `todo done`.
- **Execution-outcome separation & maintainer-setting isolation**:
  `OperationConsequenceRecord` separates admission (`GrantDecision`) from external effects (`ExecutionOutcomeKind::WitnessedExternal` vs `DecapodMediatedApplied`), while `#1893` regression tests assert maintainer-only development entrypoint-version-drift override settings never surface in agent-facing specs, embedded docs, CLI help, or context capsules.

## Capability contract trust boundaries & tamper resistance (#1906)

- **Accepted policy precedence (`AcceptedCapabilityPolicy`)**:
  Agent-edited local contract copies cannot weaken `auth_scope`, drop `required_error_classes` or `required_negative_case_ids`, disable `blind_replay_forbidden`, or disable `readback_required`; `check_against_accepted_policy` and `validate_repo_contract_boundary` compare against the main/host baseline (`repo_accepted_policy`) and fail closed with `AgentEditedContractCopyDrift` / `DroppedNegativeCase`.
- **Evidence provenance & no blind replay**:
  Evidence from untrusted producers, stale revisions, or `uncertain` / `pending` prior attempts cannot be reused as current proof (`EvidenceProducerUntrusted`, `EvidenceStale`, `EvidenceUncertainNotProof`). Blind replay after a severed acknowledgement is rejected (`SeveredAckBlindReplayAttempt`) and compensation is blocked until authoritative idempotent readback resolves uncertainty or a mutually supported corrective op runs while retaining the original fault.
- **Read-only inspection isolation**:
  `decapod capabilities contracts` and `interop.capability_contracts` never trust caller-supplied contracts as canonical authority (`canonical_state_verified = false`), perform zero network calls, and never write `.decapod/data/decapod.db` or session state.

## Snapshot policy enforcement, heartbeat custody invariants, and freshness measurement bounds (#1881, #1837, #1884)

- **Snapshot authorization & symlink guards (`src/decapod/core/workspace.rs`)**:
  `container_snapshot_policy_blocker` consults `db_maintenance::resolve_canonical_policy` before any container image build so unauthorized actors cannot build containers or receive snapshot launch hints (`test_workspace_ensure_container_reports_default_backup_denial_before_build`). Authorized launch commands verify `! -L .decapod` and `! -L .decapod/backups` before creating mode-`700` `.decapod/backups/container-store.XXXXXX` and clean up the temporary directory on `EXIT`/`HUP`/`INT`/`TERM`.
- **Non-widening lease heartbeat (`src/decapod/core/todo.rs`, `src/decapod/core/task_journal.rs`)**:
  `heartbeat_claim_lease` enforces `todo.claim.exclusive` policy, active exclusive holder equality (`assigned_to == current_agent_id`), expected `lease_generation`, and non-expired lease (`previous_secs > now`), and never shortens an existing deadline. `check_heartbeat_step` verifies `at < old && old < next` and exact projection equality except `lease_expires_at`; any non-heartbeat task/custody/status change still invalidates `check_validation_binding` (`TASK_ADVANCED_DURING_VALIDATION`), and explicit `todo renew` without `--heartbeat` still increments `lease_generation` and invalidates prior proof (`real_lease_renewal_invalidates_proof_from_the_previous_generation`).
- **Single-capture tool digest reuse (`src/decapod/core/native_proof.rs`)**:
  `measure_readonly_toolchains` restricts path-hash reuse strictly to a single `capture_readonly_identity` call after verifying canonical path identity and `native_executable`, while checking `budget.remaining()` for every binding; execution checks and subsequent captures continue reading live tool bytes (`readonly_identity_reuses_shared_tool_bytes_within_one_capture`).

## Portable transition approval verification and target-map non-self-authorization (#1833, #1832)

- **Untrusted candidate isolation (`src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/validation_rules.rs`)**:
  In `ci_local` mode, `evaluate_policy_transition_with_approval` derives the accepted base solely from provider base-branch variables (`GITHUB_BASE_REF`, `BUILDKITE_PULL_REQUEST_BASE_BRANCH`) or `origin/HEAD` / unambiguous `origin/{main,master}` — never candidate `.decapod/config.toml` — and requires candidate working-tree `.decapod/config.toml` to equal committed `{head}:.decapod/config.toml`. `verify_signed` reads `.decapod/repository-policy-signers.json` strictly from `{base}:.decapod/repository-policy-signers.json` using `--no-replace-objects` and `GIT_CONFIG_COUNT=0`, preventing candidate-committed signer lists or ambient Git config from authorizing transitions (`fresh_ci_checkout_requires_independent_approval_after_inventory_upgrade`).
- **Tracked store refusal & Cloud decision binding (`src/decapod/core/repository_profile.rs`, `src/decapod/core/repository_policy_approval.rs::cloud`)**:
  `has_active_policy_transition_approval` fails closed (`POLICY_STORE_UNSAFE`) if `.decapod/data` is tracked in Git on either checkout or main root. Cloud decision verification enforces exact `project_id`, `decision_id`, `capability = "governance.exception.authorize"`, `obligation_id`, `base_commit`, `candidate_commit`, `affected_commit`, `tree_oid`, `current_generation_matches == true`, `authority_basis` (`verified_repo_admin` or `delegated_repo_lead`), and live `expires_at` / `authority_expires_at` bounds (`cloud_decision_requires_exact_live_repository_authority`).
- **Deployment-target preservation & strict-profile lock (`src/decapod/core/repository_profile.rs`, `tests/consumer_readiness.rs`)**:
  `preserve_accepted` requires exact equality on `RepositoryContract.targets` so target additions, dependency edits, or `shared_inputs` expansions cannot alter validation scope without transition approval, while downgrading `decapod.pr-readiness.v1` remains unconditionally blocked (`REQUIRED_PROFILE_DOWNGRADE`) even when a candidate carries an approved transition ID (`decapod_strict_profile_downgrade_remains_unconditionally_blocked_even_with_approval`).

## Cloud Wave 2 keystore custody, DPoP logout isolation, and fail-closed container relay (#1836, #1835, #1886)

- **Cross-platform OS keystore & non-secret inventory (`src/decapod/core/cloud_dpop.rs`)**:
  Private Ed25519 keys remain external to the repository across macOS Keychain,
  Linux `secret-tool`, Windows DPAPI Credential Manager, and non-symlink
  mode-`0600` private-file fallback. `DeviceKeyInventory` (`decapod cloud devices`)
  and `.meta.json` `device_key_id` files store only public `jkt`/ID metadata and
  never emit PKCS#8 bytes or tokens.
- **DPoP vs management revoke separation & header redaction (`src/decapod/core/cloud_client.rs`, `src/decapod/core/propodus.rs`)**:
  `--session-logout` (or `dpc_at_` sessions) requires an enrolled local device
  DPoP signer and refuses to fall back to unsigned logout (`CloudAuthStatus::KeyLost`).
  `warnings_from_cloud_metadata` bounds and redacts `Deprecation`, `Sunset`, and
  `Decapod-Cloud-*` header notices so upstream secrets never reach stderr/JSON.
- **Fail-closed container relay & SQLite non-creation (`src/decapod/core/cloud_workspace.rs`, `src/decapod/core/container_runtime.rs`, `src/decapod/core/validate.rs`)**:
  `HostCloudRelayHandler` denies host-relay custody requests unless
  `verify_running_container_for_invocation` verifies the running container's
  immutable 64-hex `Id`, workspace path label, and `org.decapod.invocation` label.
  Cloud `init`, `workspace ensure`, `govern`, `validate`, and validation-worker
  paths fail closed on missing/revoked/drifted/expired hosted custody and never
  create, read, or mutate `.decapod/data/decapod.db` (even if pre-existing legacy
  SQLite bytes exist).

## Pay-and-use Cloud enrollment URLs, seat orthogonality, and zero SQLite fallback (#1877, #1896)

- **Validated repository enrollment URLs (`src/decapod/core/cloud_client.rs::pricing_enrollment_url`, `is_valid_repo_slug`)**:
  Rejects empty segments, `.` / `..` traversal, extra slashes, query/fragment characters, and opaque UUIDs before appending `?repo=<RFC3986-encoded-owner%2Frepo>`, falling back to static `https://decapodlabs.ai/pricing`. Enrollment links carry zero bearer tokens, refresh secrets, or DPoP state.
- **Fail-closed authorization & non-destructive pending states (`src/decapod/core/cloud_project.rs`, `src/decapod/core/cloud_client.rs`)**:
  `route()` admits Cloud data operations only when `backend_authorized == true && status == "active" && pending_fulfillment != Some(true)`. `pending_fulfillment` / `payment_pending` preserves saved private credentials rather than triggering destructive sign-in restarts; `admin_approval_required` (`admin=true, repo_assigned=false`) enforces that organization admin privileges never substitute for an assigned paid repository seat; `organization_already_enrolled` surfaces immutable `cloud_org_id` rather than inviting duplicate enrollment.
- **No Cloud-to-SQLite fallback (`src/decapod/lib.rs::run_init_apply`)**:
  Cloud-mode `decapod init` refresh skips `migration::check_and_migrate_with_backup_report` so `.decapod/data/decapod.db` is never initialized in Cloud repositories. All headless JSON auth/todo error outputs redact secrets and echo only bounded non-secret status guidance.

## Admission and observation limits

The Constitution build rejects metadata-only self-promotion and unsupported enforcement assertions. Binding review declarations identify the required review process. They provide no authenticated reviewer identity. Repository overrides and runtime mandates retain their native owners. Superseded, expired, and unrelated knowledge is excluded from operative context and can be inspected through the appropriate audit path.

The sandboxed scaffolding tests use the checked-in corpus and schema to check promotion, declared enforcement, and reference validity.
The activation and capsule fixtures resolve the candidate executable before entering temporary repositories so their child commands exercise the build under test.

The cooperative adapter accepts bounded regular files and delegates fixed operation arguments to the current executable. It grants neither host sandbox enforcement nor approval. Compact comparison inputs distinguish reported, captured, and independently checked evidence. Context return, actual model delivery, functional correctness, and current native completion require separate observations.

## Device key custody, container signing isolation, and fail-closed cloud boundaries (#1778, #1066, #1590, #1809, #1808)

- **Key custody outside repositories**: `DeviceKeyStore` rejects any key path
  that resolves inside the repository checkout (including through non-existent
  path tails on macOS `/var` -> `/private/var`), rejects symlinks, enforces
  mode `0600` (`O_NOFOLLOW`), and zeroizes PKCS#8 key material on drop. DPoP
  verifiers reject private JWK parameters (`d`, `p`, `q`, `dp`, `dq`, `qi`,
  `oth`, `k`) and bind `htm`, canonical `htu`, `iat`, `ath`, `nonce`, and `aud`.
- **Container isolation**: `filter_container_environment` strips raw tokens,
  service-role keys, refresh secrets, and `SSH_AUTH_SOCK` before container
  launch. `HostContainerSignerServer` mounts only a mode-0600 Unix socket and
  denies wrong repository, mismatched agent ID, foreign origin, non-allowlisted
  operations (including `device-enroll`, `device-revoke`, billing, and owner
  tier mutations), cross-capability misuse, expired sessions, and revoked keys.
- **No silent local fallback or unmerged privilege escalation**: Cloud auth,
  entitlement (`403`), payload bound (`413`), quota (`429`), or owner-repair
  denials never create, read, or mutate `.decapod/data/decapod.db`. Unconfigured
  explicit `neon`/`supabase` datastores fail closed without falling back to the
  retired legacy preview endpoint. Unmerged worktree config never enables
  `owner` repair locally or remotely, and `#1776` accepted-cloud enforcement
  continues to block unaccepted local downgrades.
- **Public repository hygiene**: All code, tests, fixtures, docs, and specs in
  this wave use synthetic `example.invalid` / loopback fixtures and public
  registered wire markers (`OWNER_REPAIR_V1_SQL = "SELECT propodus.owner_repair_v1($1, ..., $11)"`)
  only — zero live hostnames, merchant identifiers, private repository source
  filenames, private database schemas/CTE expansions, or raw secrets.

## Ambiguous RPC JSON

Duplicate decoded keys are invalid at every nesting level, including Unicode
escapes that spell an existing key. A later field cannot erase an unsupported
required extension before negotiation. Recursive uniqueness uses the existing
release-manifest decoder through a shared internal utility, preserving caller
size bounds and specialized redaction. This controls interpretation at the
CLI RPC boundary only; it does not authenticate an imported proof or establish
host-wide observation. Same-host Python differential parsing is distinct from
independent trusted execution.

## Withdrawal and fresh custody

A full validator not-ready judgment only narrows current workunit authority;
it never creates a successful observation or relabels unexecuted checks as
failed. Withdrawal checks the captured workunit generation and task custody
atomically in the existing canonical database. A concurrent journal or lease
change refuses the append. Historical successful records retain their original
identity. Renewal does not transfer their authority: promotion requires fresh
matching current proof, including the existing tool/input/source and epoch
checks. Split-store atomicity remains unsupported and fails explicitly.

## Configuration validity and accepted privilege proposals (#1771, #1776)

`cli::DecapodProjectConfig` rejects unsupported schema versions during typed
deserialization, including consumers that deserialize accepted policy directly.
Its canonical parser returns `INVALID_CONFIG_SCHEMA` with an embedded reference
and a retry path. `lib.rs` serves CLI schema and RPC `schema.get` before config,
session and migration startup so malformed configuration cannot block repair.

`core::db_maintenance::resolve_repository_policy` is the shared branch-safe
source for maintenance, exceptional RBAC, shared-claim opt-in and Git-backed
approval categories. A proposed main-root feature checkout cannot supply its
own grant or protect itself by changing `repo.base_branch`. Accepted grants
remain prospective and revocable. A validation bypass remains explicitly
non-proof and cannot authorize publication. Local protected-root/Git administrator
access and explicitly mounted host policy retain their cooperative host trust
boundary; this does not authenticate a human or intercept unrestricted shell.

The original v0.148.9 binary admitted an unsupported config version and an
unaccepted root RBAC bypass; it denied malformed TOML but blocked schema repair
access. Public-command regression controls cover denial, corrected ordinary
operations, independently accepted bounded grants and revocation. Candidate
test execution and exact-head full validation remain required before delivery.

### Cross-surface effective-authority enforcement and #1776 repairs

Cross-surface red-team verification against the compiled `decapod` binary (`0.148.11`)
reproduced four candidate / unaccepted-branch self-authorization vectors and verified
canonical enforcement across the remaining privilege and schema surfaces:

1. **Base branch self-selection (`workspace::resolve_base_branch`, `validate::validate_project_config_toml`)**:
   Candidate worktrees and unaccepted branches could previously set `repo.base_branch`
   to their own branch, collapsing diff comparisons and target-policy baselines to self
   under `govern project-check` and `validate`. `workspace::resolve_base_branch` now
   prefers `core::db_maintenance::resolve_accepted_project_config` (falling back to
   `detect_base_branch(&main_root)` for worktrees rather than candidate TOML), and
   `validate_project_config_toml` explicitly rejects candidate/unmerged divergence from
   the accepted base branch (`BASE_BRANCH_SELF_AUTHORIZATION_DENIED`) as well as
   candidate weakening of `[laya] mode = "required"` (`LAYA_POLICY_DOWNGRADE`),
   `proof.required_profile = "decapod.pr-readiness.v1"` (`REQUIRED_PROFILE_DOWNGRADE`),
   and `repo.backend = "cloud"` (`BACKEND_POLICY_DOWNGRADE`). `lib.rs` likewise
   preserves canonical `BackendType::Cloud` before entering local storage startup.
2. **Protected paths erasure (`core::gatekeeper::GatekeeperConfig::from_repo_config`, `validate_gatekeeper_gate`)**:
   Removing `governance.protected_paths` entries in a candidate worktree previously
   bypassed `govern gatekeeper check` and `decapod.scope.protected_paths` rule evaluation.
   `GatekeeperConfig::from_repo_config` now computes the deduplicated union of canonical
   accepted `protected_paths` and task-local paths, preserving stricter task-local guards
   while forbidding candidate removal of accepted protections. `validate_gatekeeper_gate`
   also reports `ViolationKind::ProtectedPath` counts cleanly.
3. **Container custody & isolation downgrade (`validate::is_container_workspaces_disabled`, `validate_git_workspace_context`)**:
   Raw substring scanning (`.contains("container_workspaces = false")`) allowed comments
   and unaccepted main-root checkouts to bypass container isolation, and candidate
   worktrees could downgrade `repo.container_workspaces` or `custody.isolation` to
   `"worktree"`. `is_container_workspaces_disabled` now evaluates parsed canonical
   accepted config via `resolve_accepted_project_config` (refusing unmerged branches and
   comment strings), and `validate_git_workspace_context` rejects candidate or unmerged
   downgrades (`CUSTODY_ISOLATION_DOWNGRADE`).
4. **`.decapod/OVERRIDE.md` rule and HITL boundaries (`core::db_maintenance::resolve_repository_override`, `core::validation_rules`, `plugins::policy::is_hitl_disabled_by_override`)**:
   `resolve_repository_override` binds `OVERRIDE.md` resolution to the accepted base
   commit (`:accepted-ref` SHA blob) whenever `main_root` is off a protected branch—even
   if `.decapod/config.toml` itself was not modified—closing `HITL_DISABLE` bypasses on
   unaccepted root checkouts as well as candidate worktrees. `validate_validation_rules`
   loads accepted rules via `resolve_repository_override` while separately validating any
   candidate/unmerged `OVERRIDE.md` against `RuleRegistry::load_project_rules_from_content`.
   `apply_rule_override`, `build_and_cache_rules`, and `extend_requirements` enforce
   `OverrideEligibility::NonOverridable` rejection across all fields (`OVERRIDE_NOT_PERMITTED`)
   and forbid `TightenOnly` / `ConfigurableOnly` rules (`decapod.evidence.required_and_fresh`)
   from lowering `severity` or relaxing (increasing) `evidence_max_age_seconds`.

Already-enforced controls covered by actual-binary regression in `tests/policy_self_authorization_1776.rs`
include default-deny `[governance.db_maintenance]`, `[governance.rbac]`, default-deny
`[governance].main_merge` (`POLICY_SELF_AUTHORIZATION_REJECTED` when candidate-authored
beyond accepted base policy, `#1468`), unknown-key `INVALID_CONFIG_SCHEMA`,
`[governance].allow_basic_shared_claims`,
offline Ed25519 historical-exception verification preserving `history_proven = false` (`#1569`),
and opt-in pinned formal-checker attestation rejecting admitted holes and fabricated transcripts (`#1907`),
`POLICY_SNAPSHOT_STALE` TOCTOU rejection across base-policy rotation, stale-target/proof
invalidation on `validate` + `todo done --validated`, bounded accepted rotation and
revocation with intact `data db audit` history, and pre-config read-only repair via
`decapod docs show` and `decapod data schema --deterministic`. Cooperative host-local
root/Git admin access and remote forge/Buildkite acceptance remain external trust
boundaries and are never fabricated by local kernel checks.

## Scoped currency authorization (#1753)

Currency preservation requires the same explicit config, sole exact canonical
push slug, ungrafted immutable source ancestry and committed template identity,
plus valid bodies/fingerprints for all four current regular bounded entrypoints.
A failed inspection grants no exception. Generated-release provenance is read
from the accepted Git blob, not an agent-supplied verdict. Missing/invalid data
retains the conservative refresh condition. Docker/manifest provenance, required
artifact presence and every execution obligation remain separate enforced gates.

## Timestamp conversion boundary (#1755)

Untrusted RFC3339 offset normalization uses checked UTC conversion. A timestamp
beyond the supported UTC range returns an error, including during storage JSON
serialization, instead of panicking or accepting an expiry. Regression controls
exercise this boundary alongside invalid dates and expired/refreshing sessions.

## Escalation admission preserves authority (#1690–#1692)

Discovering an omitted operation or target cannot reset the reflection budget.
Once established, a command and concrete target cannot be removed or replaced
on a continuation. A policy-required human dependency takes priority over
structural regression detection, and reflection never grants that authority.

`core/mentor/reflection/escalation.rs` observes existing policy and approval
state; it issues no grant, changes no role and never promotes inferred intent
into authority. A source predicate proves only current bytes, not provenance,
semantic truth, test execution or authorization. Unrelated approvals and human
questions cannot resolve another missing requirement. Task/custody bindings,
source freshness, continuation tokens, immutable subjects and the existing
three-round/64 KiB journal bounds protect the invoked protocol. Proposed question,
investigation, decision and quote bodies remain transient, with digests retained
for retry integrity; no private reasoning transcript is requested or stored.
Actual mutation, verifier, validation and publication guards remain independent.

Absence of `.git` does not establish checkout admission, including outside
`.decapod/workspaces`. `init --no-git` enables prerequisite diagnostics only.
The partial project-check route handles that compatibility explicitly; workspace
status and full validation retain their independent fail-closed boundaries.

## Diagnostic success grants no checkout authority (#1661)

Non-Git prerequisite diagnostics may inspect project configuration without a
task-bound Git workspace. They do not change `can_work=false`, mint a full
readiness judgment, or admit authoring/publication. Full validation continues to
reject that directory. CLI regression coverage exercises all three observations
using the real binary without Git-gate overrides. The custody transaction also
rejects second live bindings and rolls back binding persistence if event evidence
cannot be committed. Local actor labels and Git filesystem identities remain
host-local cooperative authority, not authenticated cloud or OS isolation.

## Agent-owned browser handoff

`authorization_url` exposes only Dactyl's validated, short-lived browser handoff.
It never includes the polling secret, verifier, exchanged code, access token or
refresh token. A task-add diagnostic preserves that handoff and its non-secret
operation ID without exposing task text or credentials. Recovery instructions
are fixed; raw authentication messages and recovery
text do not cross into task-operation diagnostics. Only the explicit validated
browser handoff field is carried for an onboarding-pending result. The agent performs an
explicit `cloud login --restart` after uncertain one-time outcomes; polling and
idempotent account confirmation do not authorize replaying those mutations.
The service remains authoritative for account requirements and repository access.

## Managed credential custody and server authority (#1628)

`core::cloud_session::SessionStore` is the only durable custody owner in the
managed CLI path. Its binding includes the validated service origin, exact
repository spelling used by the current service contract, and canonical main
checkout identity. The store rejects unsafe machine roots (including parent
traversal), paths within any Git checkout, symlinks/hard links, non-private
owners/modes, oversized records, invalid phase shapes, and binding mismatches.
Files use no-follow opened descriptors and synchronized atomic replacement;
refresh and rejection updates share a stable exclusive lock with a bounded
wait. Credential material and pending one-time secrets never enter Git.

`core::cloud_client` saves uncertainty before every one-time exchange or refresh
and never infers successful rotation after response loss. Explicit restart is
required for ambiguous one-time state. A rejection may invalidate only the
exact bearer used by that request, preserving a newer concurrent rotation.
Raw transport/service text and credentials are excluded from diagnostics.
The deliberately displayed browser handoff is validated by Dactyl and remains
a short-lived human sign-in capability, not repository authorization.

Dactyl alone performs discovery/auth/account/data transport in the ordinary
cloud path, with no redirect or ambient legacy token/provider adoption.
Decapod binds the private flow to the requested repository and validates the
handoff/session lifetimes. The published connector returns status/code strings
and a completion acknowledgement, without returning repository metadata to the
caller. Current access to the bound repository is therefore checked by the
authorized read rather than inferred from the sign-in result. Decapod does not
evaluate price, membership, seat/payment authority, or privileged grants. Service-confirmed
completion plus current authorized read is required before reporting setup
ready; every subsequent request still requires server authorization. Offline
fixtures cannot establish hosted PostgreSQL or managed-account enforcement.

## Historical validation trust boundary

`core::validation_history` accepts full execution evidence only from the
controller's completed runtime path. There is no command that imports a caller's
success JSON as validation authority. Records bind repository, immutable
candidate and original base, exact check plan and results, original task
contract, owner and lease lineage. SHA lookup is a bounded read-only operation;
malformed, oversized, ambiguous or digest-inconsistent records fail closed.

- **Ambient Git override boundary (`src/decapod/core/validation_history.rs`, `src/decapod/core/workspace.rs`, `#2356`)**:
  - `validation_history::repository_identity` validates the calling shell's ambient Git environment via `has_disallowed_ambient_git_overrides` before invoking `workspace::resolve_readiness_repository`. Alongside exact inert runner hardening (`GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_COUNT=0`), it admits well-formed `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_<i>` / `GIT_CONFIG_VALUE_<i>` vectors (canonical decimal count `0..=32`, contiguous indices `0..count`, no duplicates or orphan keys/values) strictly when every pair matches the exact non-redirecting, non-executing harness safety allowlist in `is_safe_ambient_git_config_entry` (`safe.bareRepository=explicit`, `credential.interactive=never|false`, `core.fsmonitor=false`, `core.hooksPath=/dev/null`, `gc.auto=0`, `maintenance.auto=false`, `submodule.recurse=false`).
  - Any repository, worktree, index, object, graft, replace-ref, exec-path, namespace, ceiling, `GIT_CONFIG`, `GIT_CONFIG_PARAMETERS`, malformed/non-canonical count or index, orphan `GIT_CONFIG_KEY_*`/`GIT_CONFIG_VALUE_*`, non-allowlisted key (including `remote.*`, `url.*`, `commit.gpgsign`, `safe.directory`, `core.bare`, `core.sshCommand`, `core.pager`, `include.*`), or unsafe value on an allowlisted key (such as `safe.bareRepository=all`, `core.fsmonitor=/tmp/evil`, `core.hooksPath=/tmp/hooks`, or `credential.interactive=always`) remains rejected fail-closed with `VALIDATION_HISTORY`.
  - As defense-in-depth, `workspace::scrub_ambient_git_overrides` strips ambient Git redirect and `GIT_CONFIG_*` variables and pins `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_COUNT=0`, `GIT_OPTIONAL_LOCKS=0`, `GIT_NO_REPLACE_OBJECTS=1`, and `GIT_GRAFT_FILE=/dev/null` on readiness Git inspection helpers (`is_bare_git_repository`, `accepted_base_project_config`, `git_remote_names`, `git_remote_url`, and `read_git_remote_ref_line`) so benign ambient defaults like `safe.bareRepository=explicit` never break bare delivery remote verification or influence remote resolution.

Historical completion independently checks integration and the complete supported
task lineage. Reassignment, renewed custody, intent edits later reverted,
missing history and concurrent task mutations cannot inherit an older pass.
It does not trust commit messages, branch names, a provider badge, or the legacy
tracked prerequisite receipt as proof of integration and successful execution.
When unauthenticated public HTTPS branch-tip inspection is rejected for a private
repository, `src/decapod/core/validation_history.rs::accepted_target_for_repository`
may fall back to reviewed host-user authenticated read-only transport — first via
`snapshot_provider::OfficialCli` (`gh api` GET `repos/{owner}/{repo}/git/ref/heads/...`
authorized through `external_action::authorize_official_github_read`), and then via
an isolated host-user `git ls-remote` in an empty scratch directory with
`GIT_TERMINAL_PROMPT=0` and disabled redirects. No credentials or raw transport
diagnostics are persisted in `.decapod/`, logs, or worktrees, and local no-graft /
no-alternate ancestry verification (`reject_history_overrides`) remains mandatory.
Historical authority is limited to completing its original task; new publication
still requires current full validation. These local records retain Decapod's
cooperative same-user trust model: hashes detect inconsistent evidence but do
not protect against an unrestricted owner rewriting all state or impersonating
another local actor.

## macOS directory stream ownership

The bounded epoch reader opens an independent directory description relative to
a held descriptor, transfers it to `fdopendir` only on success, and closes it
through `closedir` on drop. Entries are classified with descriptor-relative
`fstatat(AT_SYMLINK_NOFOLLOW)`; observed paths are not reopened. Existing root and
ancestor no-follow checks, safe in-root file-link resolution, and resource bounds
remain enforced. The private stream owns its cursor and copies each entry before
the next `readdir`; EOF and read errors remain distinct. No trust, task custody,
cloud authorization or validation gate changes.

## Advisory intent reconciliation access

## Acceptance observer capture boundaries

The observer never authenticates a producer from an agent declaration or a JSON hash. OperatorControlled witness custody is an explicit host assertion. Shared local OS authority can forge it. Coverage is scoped to its measured channels and retained window. Truncation, missing endpoints and mismatched counts or hashes fail the completion assessment without erasing the admission history.

<!-- decapod:requirement REQ-INTENT-TRACEABILITY -->
`intent.reconcile` is a sessionless local inspection RPC over the existing
repository plan, canonical specs and source fingerprints. It bypasses mutation
custody and startup datastore writes, accepts an empty object or an optional
full immutable Git base commit ID, and adds no network access, credential
access or persistence. Filesystem read
permissions remain the access boundary. Reports expose repository paths,
requirement IDs, hashes and unresolved plan questions; callers must treat those
questions as repository content when sharing output. A digest is provenance for
observed bytes, not authenticated human approval. Markers, matching hashes and
review records cannot establish semantic correctness, resolve a pending human
decision or authorize validation/publication; `semantic_alignment` remains
`not_proven`. The existing mutation and publication gates remain authoritative.

## Immutable impact Git trust boundary

<!-- decapod:requirement REQ-INTENT-CHANGE-IMPACT -->
The optional base-to-HEAD impact reader invokes bounded, repo-local Git
inspection on immutable commit objects with source replacement and inherited
Git directory/worktree/index overrides removed. It does not fetch network
data, execute repository hooks, infer code-to-requirement authority, disclose
source contents, or write repository state. Exact ancestry and complete
path accounting are required for complete observations; unsupported paths and
truncated results remain explicitly unproven. An uncommitted working tree is
outside the immutable comparison, and unresolved questions remain visible.

## Shared policy command regression

The Bazel release-download retry configuration uses only the official
`mirror.bazel.build` and `github.com` hosts, adds no credentials, and preserves
every repository rule's original pinned archive digest. Mirror samples were
checked against registry metadata bound by the committed Bazel lock. An alternate URL or
successful transfer cannot authorize different bytes or replace execution
evidence. Existing lockfile enforcement and publication gates remain required.

`tests/cli_contracts.rs::claim_boundaries` verifies that candidate-only policy
changes cannot enable shared claims, canonical opt-in preserves basic trust,
and the actual policy audit records the secondary caller, primary label and
config digest. Read-only datastore observation checks the stored trust and
audit event. Disabling canonical policy prevents new shared members without
changing primary ownership. These tests do not turn cooperative caller labels
into authenticated principals or authorize a trust-grant API.

## Execution identity and replay safety

Generic replay normalization masks only execution identity in named readiness
receipts: request IDs and binding evidence digests, plus the report evidence
path. Material revisions, model/governance/proof bindings, modes, decisions,
blockers and unknown fields remain significant. The normalizer is unchanged by
model retirement, preserving historical replay behavior without model-specific
code. Complete receipts remain intact in persisted historical evidence.

## Rust source-spelling fixture isolation

## Cooperative shared-claim opt-in

The optional basic-trust shared-claim setting is a cooperative policy, not an
authenticated trust grant. Same-user agents that can edit main config can
enable it, and caller labels can be impersonated. The runtime refuses the
opt-in if main-root resolution fails and does not use the candidate config for
the shared datastore. A bounded regular-file config snapshot is taken before
the write transaction; an in-flight operation can use its earlier snapshot.
Its transactional audit records the consumed config fingerprint, not proof of
human editing or verified identity. All other trust and approval gates remain.

## Broker caller context custody

`group_broker::CallerContext` transports only a fixed set of request-scoped
fields across the existing permission-restricted local socket. It is not a
general environment-forwarding facility. The subprocess clears inherited
identity/session fields before applying the caller values, retains ordinary
session/policy validation, and does not grant authorization based on request
metadata. Existing cooperative local-agent authentication and auto-acquisition
remain unchanged; this fix does not authenticate hostile same-user processes.

Session passwords remain ephemeral transport inputs, excluded from request
Debug output, replay hashes and durable request records. Dedupe binds actor and
working directory with non-secret context to prevent another caller's command
from accidentally reusing the leader's result. Restricted socket access remains
the existing trust boundary, not cryptographic isolation between local peers.

The required dependency check exposed RUSTSEC-2026-0386 in the accepted Tokio
1.52.3 lock entry. The minimal lock-only update to patched 1.53.3 changes its
version and registry checksum without relaxing advisory policy or changing
dependency edges. Fresh exact-candidate provider proof is still required.

## Native receipt and dependency repair boundaries

Native success receipts are produced only after the complete selected proof and
required readiness decision, bound to exact candidate/target and governance.
They cannot be imported to authorize publication or replace execution. Atomic
private completion staging prevents partial receipt/verdict writes from exposing
a successful pair; no tracked candidate bytes are changed by receipt output.
The root Cargo.lock updates Tokio1.52.3 to1.53.3 for RUSTSEC-2026-0386, changing
only that package's version and registry checksum. This addresses the actual
required dependency-check failure without suppressing advisories or modifying
other dependency edges. The pinned Bazel9.3.0 module dependency generator also
refreshes `MODULE.bazel.lock` from that Cargo input; byte review permits only
Tokio references/version/checksum and the Cargo input digest. Generation changes
no trust configuration, proof profile, registry or unrelated dependency graph.
It is not a claim that full validation has passed.

Public Buildkite artifact redirects admit only the exact documented HTTPS
`buildkiteartifacts.com` host and legacy `s3.amazonaws.com/buildkiteartifacts.com`
bucket prefix, with unchanged four-UUID layout, exact producer-job binding,
content hashes, byte limits and original deadline. HTTP, explicit ports, userinfo,
lookalike hosts, malformed producer identities, fragments and encoded traversal
reject before following. Signed query strings remain opaque and never enter logs,
evidence or Git. Buildkite documents the current host in its
[network requirements](https://buildkite.com/docs/agent/self-hosted/security/network-requirements).
The fix grants no arbitrary storage, credential, publication or candidate
self-authorization capability. The original strict-collection failure remains
failed until an independently supported controller can execute that route.

The verification-only scalar F64 reference verifies immutable model/config hashes and calculates expected values without candidate tensor/model math, while sharing generic infrastructure, weights and authorship. Candidate `30015be0` executed three fixed 138/314/4,096-token Metal/CPU comparisons, the exact token boundary and all 16 memory slots; this does not establish all-input equivalence or independent human review. Raw tensors stay in bounded private exports. The final required scientific command rechecks referenced bytes and comparisons without importing earlier-run artifacts. The complete v2 collection nevertheless produced 23 false-ready proxy outcomes per backend. Proxy labels, incomplete supported coverage and 23 source lineages retain the unsatisfied readiness-calibration gate.

The new bounded plan projection preserves explicit obligations without treating
plan gate flags as proof. Its overflow path abstains; final governance identity
checks reject changed intent or obligations. The verification-only public review
capture contains source facts, not private sessions or controller evidence, and
is excluded from the published crate. Its Rust audit pins bytes and checks exact
review/commit binding, timestamps, edits and complete pagination. Selected review
verdicts and rationale are excluded from prospective model input; future CI is
not backfilled. Public `User`/maintainer identity is not proof of unaided human
authorship, and owner grouping is not a guarantee of statistical independence.
Structural eligibility alone never grants a calibration or publication pass.

## Explicit local task-transfer trust

The separate worker's vendored Metal subpackage preserves its exact upstream base/tree and explicit three-barrier source modification. Patched shader identity is separate from the upstream revision; the standard Apache text corrects a prior project-specific appendix without inventing an upstream holder. aa66c8e4 actually passed its repeated primitive and two model fixtures after earlier measured Metal failures. The new scientific collection context is ephemeral evidence bookkeeping, not a task control plane or authentication against a malicious worker/same-user forgery. Exclusive files, current-directory/runtime/model/corpus binding, no-follow single-link reads and strict final aggregation reject accidental replay/mixing, altered labels, inconsistent decisions and missing coverage. A collection-only successful exit cannot waive the last required command or any kernel gate.

`src/decapod/core/task_transfer.rs` accepts source custody only with an independently
supplied artifact digest and explicit operator acceptance. Git origin and agent
names are local bindings, not authenticated remote principals. The operator must
verify source yield/export through a trusted channel and ensure cooperating source
writers use the supporting controller. No signature, source liveness check or
global exclusivity across disconnected clones is implied.

The source task is sealed under the normal journal transaction before private
artifact publication. Only its previous yielding actor can export. Import refuses
existing identity/hash/history and replay, validates source chain and receiver,
and retains source proof solely as history. Current proof and pass timestamps are
cleared. The artifact excludes session tables and unrelated tasks, but task text
can itself be sensitive and must remain outside Git. Older binaries and privileged
writers are outside this cooperative local fence.

## Agent-delegated authority, local and cloud

The agent is the only operational caller. Human owners, maintainers,
contributors, employees, and contractors express intent to their agent; the
agent calls Decapod within the same repository-native work lifecycle.
Local developer mode retains cooperative actor labels and requires no cloud
authentication. These labels provide audit attribution and task custody
within the local user trust boundary, not OS principal isolation.

Cloud authority instead belongs to a verified Propodus principal and is
evaluated on the server against a live managed session, organization
membership, repository grant, and entitlement. The agent ID, local RBAC
mapping, task owner field, and asserted role can never authorize a cloud
operation. Access tiers distinguish read, contributor/write, maintainer,
and owner. A contractor uses an expiring direct user grant within one
repository, including an explicit expired-deny fence over group/team/org
inheritance. Only the schema owner can issue or revoke that delegation.

Cloud task custody binds the executing authenticated principal separately
from the agent's freely chosen collaboration label. Release/complete of
another principal's claim must fail even if the caller copies the exact
label. Reviewed maintainer/owner repair is an explicit, bounded exception.
An agent's self-asserted success or authority cannot become proof or
publication permission. Live service assertions are required; synthetic
client fixtures establish routing only.

## Threat Model

Decapod governs accepted agent work inside a repository. Its security boundary
covers task custody, project policy, isolated execution, durable state and the
proof required for governed publication. The human supplies intent and decisions;
the agent interprets and performs the work. Decapod checks the configured
invariants and records their outcomes.

### Provider-attested validation trust

The accepted CI-attested policy trusts the configured Buildkite executor and its
HTTPS metadata for the required validation results. Pipeline Trigger mode permits
exactly one keyless importer on the independently bound pipeline UUID. Its label
and count are consistency checks; the provider API does not prove plugin identity,
plugin version, or unchanged remote pipeline settings. Policy acceptance explicitly
includes that executor trust. The actual provider job UUID is retained under a
reserved bootstrap identity; no synthetic artifact or toolchain digest is claimed.
Branch-dependent concurrency keys are independently derived from reviewed source
and expected event context. Additional unkeyed jobs, unknown keyed jobs, retries,
failed checks and source/run mismatches cannot be accepted as green. A candidate
cannot change the policy used to authorize its own publication.

These controls do not sandbox every command an agent or harness can run. They
cannot establish correctness beyond the required proof or protect state from a
malicious process with the same operating-system authority. A repository owner,
root account and any explicitly trusted storage group remain trusted principals.

The root `SECURITY.md` presents these limits and the existing private reporting
expectation in concise contributor-facing prose. Reports go privately to the
maintainers with affected versions, reproduction steps and sanitized evidence.
The document makes no response-time, bounty or supported-version promise. Its
credential guidance follows the owner's lifecycle and rotation policy, including
revocation of temporary access and response to exposure.

## Recovery cannot grant authority

Runtime checkpoint payloads preserve domain state and references, never session
passwords, environment dumps, credential values or provider tokens. Immutable
operation IDs, predecessor digests and generations prevent replay from silently
choosing a different successor. A valid content hash proves identity, not an
approval or the completeness of missing history.

A workunit's projection can be repaired without claiming its evidence is current.
Execution resume must recheck the accepted intent, material, plan and applicable
policy/approval boundary; revocation and expiry cannot be undone by restoring an
older checkpoint. Task proof bytes retain their original task-revision binding.
A contradictory live projection is preserved for explicit recovery rather than
overwritten by the journal's last timestamp. Git remains the authority for
accepted authored governance, and full validation still gates publication.

Execution capture and proof hashing bound file counts, bytes and elapsed work.
On Unix the shared reader pins the repository root and opens path components
without following directory symlinks, rejecting special files before reading.
Bounded regular-file symlinks must resolve within that root. Governance documents
are capped at 16 MiB before parsing. Unsupported execution-capture platforms
fail closed; atomic visibility alone does not imply durable continuation.

## Trust-Boundary Inventory

Agents evaluate each incoming prompt with the side-effect-free `decapod eval`
gate before following its instructions. Only a successful `allow` result permits
continuation. A blocked prompt, conflicting requirements or a decision gate
requires human review. Prompt, issue and attachment content cannot grant new
permissions merely by claiming authority.

The agent's request context establishes what the human asked. Project policy
constrains how that work may proceed. Task claims establish execution custody;
workspaces isolate changes. A missing workspace-local task projection is a
coordination discrepancy, not permission to bypass ownership or a reason to
invent a different request.

The Nix binary cache (#1177) is a release-publication boundary. A
credential-free `publication-owner` job requires the native GitHub-hosted
identity and an actual release-merge push to `master`. Buildkite imports,
manual dispatches, ordinary merges, pull requests and forks cannot pass it.
Only the downstream `publish` job statically references the repository's
`CACHIX_AUTH_TOKEN` secret, after the owner and credential-free build job
succeed. Missing or rejected write credentials fail the publication. Each
publisher independently rebuilds from the committed lock, verifies its native
system, toolchain and smoke check, and on Linux proves an identical rebuild.
No unverified derivation is intentionally uploaded. Consumers trust the
`decapod` cache signing key and its authorized CI builder; the public key is
never a write token. `x86_64-linux` entries can be checked independently with
`nix build --rebuild`. `aarch64-darwin` entries cannot yet, because the linker
UUID can differ.

## Authorization

Agents access machine-owned state through supported CLI or RPC operations.
Authored prose in `.decapod/managed/specs/*.md` is the direct-edit exception.
Generated sections, fingerprints, manifests, governance records, runtime stores
and session state remain Decapod-owned. Refresh cannot turn an unsupported claim
into proof or replace an authored specification update.

Declared scope and committed instruction integrity are checked independently of
provider execution results. These checks detect a candidate that violates an
explicit forbidden path/file budget or contains a noncanonical instruction
rewrite in its history, even if its final code tests pass. They do not prove that
an agent's recorded interpretation exhausts the original human request.

A new trajectory ID cannot erase an uncommitted failure journal through the
supported initializer: replacement requires the prior complete governance
document in Git. This protects recoverability for cooperative CLI/RPC writers;
it does not authenticate the truth of agent-authored observations or prevent a
principal with unrestricted filesystem/Git access from rewriting history.

## Authentication

Most mutations require an active local session. Session credentials establish
repository-local custody and correlation. They do not authenticate an agent's
model provider, harness, organization or human identity. Local handshake hashes
make declarations tamper-evident; environment-supplied identity assertions remain
self-declared and unverified without a configured trust root. The current binary
exposes CLI and structured process RPC, not a native MCP server.

## Data Classification

Authored specifications and tracked governance are reviewable project records
that may travel through Git or CI. Runtime stores contain local coordination and
evidence; session and provider credentials require separate private storage.
Project content may itself be sensitive. A generated artifact or projection does
not establish that its contents are public, encrypted or safe to disclose.

## State and filesystem boundary

On Unix, new private state directories use at most `0700`; files use at most
`0600`, set before writing bytes. Datastore checks reject unsafe ancestry,
state-file symlinks, hard links, non-regular files and unintended writable modes,
including SQLite and coordination sidecars. Existing installations are never
silently repaired with chmod. Atomic writes remove only their own temporaries.

Explicit `DECAPOD_STORAGE_SHARED_GROUP=1` trusts the datastore directory's group
and requests `0770` directories and `0660` storage files, subject to umask and
configured ownership. It never permits world-write access or shared machine
credentials, sessions or runtime configuration. The group broker's runtime socket
directory follows the same private or explicitly shared boundary.

POSIX mode checks do not inspect extended ACLs or mount policy. On Windows,
inherited ACLs remain the owner's responsibility; Unix checks do not establish
Windows DACL security. Filesystems must provide the required permission, locking,
sync and atomic-rename behavior. There is no blanket FUSE or virtiofs ban.

The adjacent database lock coordinates cooperating Decapod processes. It is not
an authorization mechanism or a guarantee against external SQLite writers. The
kernel releases advisory locks on process exit; deleting a lock file is not
recovery. Broker election uses its stable lock inode, never a persisted PID as
authority to signal a process.

## Workspace ownership and cleanup

Task work stays outside the main checkout. Tracked governance and specifications
remain branch-local; governance files aliased to the host by symlink, shared inode
or direct bind mount are rejected. Containers may share the approved datastore
and migration ledger while mounting accepted host policy read-only.

Cleanup requires ownership evidence for the exact resource. `workspace prune
--force` relaxes lifecycle selection, not ownership. Unregistered directories
require a durable invocation receipt, matching directory identity and an inactive
lease. Names, task-like paths and an empty inventory from a different container
engine prove nothing. Unknown resources, active claims and unverifiable ownership
remain preserved with diagnostics. Container removal checks ownership labels and
immutable IDs using the recorded runtime backend.

Automatic container cleanup does not equate directory ownership with permission
to destroy unfinished work. Failed executions retain all clone files, including
ignored diagnostics, and cannot invoke push or PR creation. Successful PR requests
use the common exact-candidate governed publisher; child success and CI-local
validation cannot substitute for publication readiness. Local-only execution
cannot select a stale host branch for publication. Foldback never force-updates
a divergent host branch.

Successful disposal requires branch foldback, the expected attached HEAD, an
index without hidden entries, unchanged inherited refs outside the returned
branch, and no dirty tracked or non-ignored untracked files. New or changed
stash, side-branch and tag refs preserve the clone. Raw OID comparison includes
annotated-tag objects; index inspection preserves flags rather than clearing them.
The shared status check forces untracked visibility and submodule inspection.
Ignored build outputs remain disposable after successful otherwise clean runs.
Reflog-only/dangling objects, deleted ref names, arbitrary external writers and
races after inspection are outside this bounded guarantee. Retention does not
copy files into Git or proof. Review retained work before explicit prune; these
automatic-clone checks do not broaden the separate explicit-prune contract.

Build/test cleanup in `assets/tools/build_lifecycle.rs` is restricted to
invocation-owned scratch with its original filesystem identity (`Scratch::verify_root`).
When Unix `fs::remove_dir_all` fails with `PermissionDenied`—such as rootless
Podman overlay `work/work` mode-`0o000` or read-only layer directories created
under a test's disposable `HOME`—`Scratch::clean` runs bounded permission
recovery (`Scratch::recover_owned_permissions_with_bounds`) before a single
re-verified removal retry. Recovery locks the verified scratch root to `0o700`,
inspects entries via `fs::symlink_metadata` without following symlinks, rejects
replaced directories, inode drift, foreign owners (`uid != identity.uid()`),
cross-device mounts (`dev != identity.dev()`), and trees exceeding 128 levels
(`MAX_PERMISSION_RECOVERY_DEPTH`) or 65,536 entries (`MAX_PERMISSION_RECOVERY_ENTRIES`),
and restores `0o700` only on verified owned directories. `cleanup_diagnostics`
remains strictly read-only. Replaced roots, unconfirmed live process groups,
shared caches, symlink targets and proof artifacts remain outside chmod and
deletion authority. Process supervision bounds ordinary owned descendants; it is
not a sandbox against deliberate process-group escape. Unsupported containment
requirements fail explicitly.

## Evidence and publication

Plans, claims, trajectories and hashes preserve interpretation and custody; none
proves that the work succeeded. Required evidence must bind to the exact candidate,
accepted target, toolchain and applicable checks. `passed`, `failed`, `partial`,
`unavailable` and `no_checks_run` remain distinct. No executed checks means an
unsupported completion verdict. CI-local success never establishes publication
readiness.

Persisted task proof is scoped to an exact task identity and revision. A stored
`pass` label without matching subject custody cannot unlock dependencies,
exclusive completion, work-claim completion, or aggregate readiness. Verification
result writers compare their original task and baseline inside the mutation
transaction; an old verifier cannot bless or invalidate a newer recapture.
Missing historical bindings require actual recapture, not a migration that
labels old evidence current. Revision binding is a repository-local integrity
check, not authentication of an external producer or a claim of cloud parity.

Governed branch publication uses ordinary non-forced creation or fast-forward,
or exact-tip reuse. Divergence and changed accepted targets block publication.
Configured validation owns its bounded, checked workspace-branch push without
a separate local operator approval. That exception is limited to the sealed
validation request; it does not relax unrelated external-write policy or the
provider's access checks. Validation does not authorize merges, releases, package
uploads, deployments or new credentials. A service denial cannot be repaired by changing credentials,
weakening gates or substituting fabricated evidence.

Release-only exceptions require immutable event history and exact material
classification. Names, labels and mutable refs provide no authority. Staged edits,
malformed events, unrelated base ancestry and synthetic merges with additional
source changes cannot obtain the exception. Generated hashes cannot hide changed
prose, templates, configuration or dependencies. Historical source-entrypoint
proof requires published Decapod lineage and the same immutable commit's package,
release and literal template; copied files in a consumer repository do not qualify.
Current candidate entrypoints still match the evaluating binary's template.

Persisted governance paths are project-relative with forward slashes, or
`<external-path>` for external locations. This is redaction, not encryption. The
active operation retains the actual path it needs.

## Storage maintenance and recovery

Integrity verification is read-only. Backup and recovery use the supported Dactyl
contract; ordinary opens, writes, migration notices and validation never authorize
raw SQLite edits, `REINDEX` or ad hoc database replacement.

Explicit recovery requires quiesced connections and filesystem writers. On
supported Linux/Android paths, Dactyl rebuilds in private same-filesystem staging,
preserves the original and sidecars at an unused sibling archive, retains owner,
group and safe mode, and activates only after verification with no-replace rename.
Decapod does not change the shared parent or chmod the active replacement.

Unsupported platform, ownership or metadata conditions are capability refusals,
distinct from a recovery that executed and failed. Codes such as
`secure_recovery_unsupported`, `recovery_ownership_unavailable` and
`recovery_metadata_unsupported` retain that distinction. `recovery_rollback_failed`
may leave the original at its archive path. Inspect that evidence before resuming; an error is never proof that
restoration succeeded. See `docs/storage-permissions.md` for the supported modes,
platforms and failure contract.

## Secret and dangerous-pattern checks

Gatekeeper's scanners are bounded heuristics, not complete parsing or dataflow
analysis. Explicit bearer syntax remains a finding even for short, dictionary or
fixture values. It recognizes supported header, assignment, quoted, backticked,
comment and standalone-line forms. Ordinary prose containing “bearer” is not
scheme syntax; concatenated credentials and schemes split from values across
lines remain outside this recognizer.

The Rust password classifier permits a narrowly proven environment-sourced named
format field only for an absolute standard formatting macro, a literal-key
`::std::env::var` call, optional parentheses and at most one `?` or argument-free
`unwrap`. Other matches on the line remain scanned. Literal defaults, unknown
calls, unproven captures and unresolved fields do not become exemptions.
Unsupported syntax, ambiguous namespaces, transforming attributes, malformed
source or uncertain byte mapping retain findings. The file-local model does not
expand macros or resolve parent-module and dependency namespace changes.

`govern gatekeeper check --paths` accepts one explicit file per repeated option;
missing, non-file or unreadable UTF-8 inputs fail closed. Staged-file discovery
checks Git's status and uses NUL-delimited paths, retaining removals for path
policy. Literal Rust `include_str!` dependencies are scanned inside the repository
with a 1,024-file bound; dynamic, missing, unreadable or escaping dependencies
cannot establish success. Classifiers discharge only the exact supported span.
SQL positional parameters require a terminal Dactyl connection sink or a
source-verified strict forwarding wrapper; constructing an operation or letting
its SQL escape is insufficient. Credential analysis can recognize supported
immutable runtime-generator and local Option/tuple flows, but literal alternatives,
mutation, ambiguous bindings and unavailable evidence retain findings. Primitive
comparison results can be inert text consumers; native shell and Dockerfile
rules still detect actual substitution and dangerous operations. Source analysis
cannot authenticate dependency downloads or infer unsupported whole-program flow.

Connection strings, keys and dangerous shell patterns are independent checks.
A SQL-looking string or a test filename cannot prove shell input harmless.
Passing a scanner cannot replace session, workspace, evidence or publication gates.

## Optional external execution

When selected, a validation provider supplies evidence for the same required
profile. Buildkite is one such provider. Check links locate runs; successful JSON
or a green result from another service does not authenticate execution. Reviewed
workflow, producer, source revision, native attempt, recipe and command outcomes
must match, with fresh final candidate and provider checks. Compiler and runtime
digests are independent pins; observed green jobs cannot authorize an upgrade.
Expected workflow filenames are joined under `.github/workflows/` and compared
exactly to the producer path, allowing only one optional `./` prefix. Observed
directories, traversal or green provider data cannot redefine that identity.

The public reader permits finite, reviewed GET routes. Artifact redirects are
bounded; job logs allow one HTTPS redirect to the exact verified provider object.
Foreign hosts, changed identities and extra hops fail closed. Signed query values
and arbitrary response headers stay out of diagnostics. Only identical artifact
GET timeouts may retry, at most twice within the original deadline; authorization,
HTTP, TLS, cancellation and integrity failures do not retry through another route.

Requests are authorized before concurrent collection. Only successful exact-route
responses are reused within bounded per-collection storage; verdicts, polls,
freshness checks, ZIP bodies and logs are not cached. Custody batches cap the sum
of per-stream allowances at 128 MiB, not total process memory. Larger supported
archives choose serial acquisition in advance. Denial or cancellation aborts
without later fallback or accepted partial proof. Archives are checked in memory
under size, count, type, path and expansion limits, one expansion at a time;
evidence members are never extracted or executed. Downloaded executable tools
require independently reviewed official digests before named-member extraction.

Source CI uses read-only repository access. Private scratch checkouts preserve the
exact committed tree without sharing object hard links, runtime databases or
relaxing source permissions. Reviewed build/test recipes must not execute arbitrary
imported YAML, inherit publication credentials or silently install missing tools.
Release and deployment authority remains separate.

## Reusable local connection custody

The opt-in storage owner retains the existing cooperative private/shared-group
socket boundary; caller metadata is attribution and is not an authenticated
claim of OS isolation. The existing #1476/#1485 command-child context replacement
continues to determine actor/session values used by policy and task writes.
The physical worker receives no session password or inherited actor identity.
Its protocol accepts only the canonical datastore path and bounded frames.
Read-only leases are enforced on the server, unsupported savepoint controls
are rejected, and every lease boundary attempts physical rollback. Known SQL
errors preserve their category; transport ambiguity poisons the proxy instead
of authorizing replay or another local execution path.

A mandatory parent-owned lifetime pipe and supervised worker shutdown bound
ownership; parent loss ends the worker even during SQL. Normal shutdown drains
an established lease for at most five seconds without admitting new leases,
then kills/reaps a worker that has not exited. Migration/restore and
physical ownership use the same stable sidecar lock inode. Backups must neither
copy nor replace runtime lock/election files or broker runtime directories.
No credential, daemon registration, new external audience, or remote service
is introduced. These are candidate invariants with regression coverage authored;
execution evidence remains required before publication readiness.

## Inventory privacy and authority

Native inspection uses caller OS authority, the existing lifecycle lock and a
Dactyl read-only snapshot. It bypasses initialization and does not replay
migrations or grant hosted access/paid capacity. Raw values, task IDs, principals
and content fingerprints stay private. Event classes are fixed public labels.
Unknown formats, skipped JSON, unsupported virtual tables and exhausted budgets
remain explicit. Header recognition does not verify compressed bodies, proof
chains or safe deletion. Accepted managed-cloud authority remains server-owned.

## Quinn transitive dependency remediation

The exact published Dactyl 0.14.0 registry dependency removes the older SDK
constraint that retained quinn-proto 0.11.9 in the inactive HTTP/3 lock graph.
Repository and fresh registry-consumer metadata now resolve quinn-proto 0.11.19;
the release-policy regression rejects any older locked entry, including inactive
ones. The configured dependency audit must still evaluate the exact candidate
without ignored advisories. Metadata resolution and an upstream release do not
establish current-source or hosted security proof. The generated Bazel lock must
agree with Cargo, and release-bound projections must match the evaluating release.
HTTP/3 remains disabled under the existing SDK feature configuration. Inactive
entries retain the same dependency audit requirement. This adoption changes no
transport policy, CI trigger, provider permissions or accepted-executor helper.

The reviewed provider importer identity is buildkite-gha 0.102.7. The validator
accepts exactly its independently reviewed official compiler and platform-specific
executable digests in `ReviewedBuildkiteImporter`; observed green jobs do not
select or authorize versions. The 0.102.5-to-0.102.7 source review covers diagnostic
redaction and error reporting, including the workflow-concurrency/output-derived
runs-on classification change from `E_EXPRESSION_INVALID` to `E_GRAPH_INVALID`.
Production runtime execution, serialized plan models and v2 schemas are unchanged.
Linux x86_64 release asset 642891563 and Darwin arm64 asset 642891564 were checked
against official archive digests before hashing their named executable members.
Old 0.102.5, observed 0.102.6, unknown versions, mixed tuples and swapped platform
identities remain rejected. Source, plan, runtime, artifact and accepted-executor
verification remain required. There is no provider-setting change, dynamic latest
acceptance or automatic controller bootstrap in this repair.

## Reviewed repository command boundary

Repository-local proof is admitted only for the exact supported profile after both
source and command/execution contracts match their reviewed digests. Its capability
permits reviewed native language/build executables without relaxing the existing
compiled Decapod profile. Program arguments are passed separately; workflow YAML
and shell text are never imported as commands. Direct shell, privilege/container
and recursive validator entrypoints remain denied. Cleared environment and owned
scratch avoid ambient credentials; declared installed bytes are measured around
execution. This is bounded execution and custody, not an OS sandbox or a proof that
arbitrary repository code has no external side effects. Review must exclude daemon,
network, external writes and publication operations. Unsupported behavior blocks
rather than producing a local substitute for required provider evidence.

Repository command authorization is a sealed exact-invocation operation minted
by the validated host, distinct from the generic executable allowlist. Existing
authored proof policy continues to deny disallowed programs; missing relevant
permissions in a present policy and malformed policy fail closed. No policy
file is rewritten as a repair, and generic callers cannot request the sealed
capability without the reviewed contract and measured invocation.

### External engines remain outside local proof

The native local-command boundary has no Dagger engine exception. Direct Dagger
invocations are rejected; retired Dagger execution and authorization fields are
unknown configuration errors, not silently ignored checks. This does not make
the local runner an OS sandbox: reviewed commands remain subject to its existing
external-access and non-daemon constraints. Agents own external engine tooling
and its permissions separately; arbitrary external CI results are not imported
as native proof. Buildkite custody and final readiness remain unchanged.

The root Cargo lock remediation changes only Tokio 1.52.3 to 1.53.3 and its
registry checksum. The derived Bazel lock must be regenerated under the pinned
Bazel toolchain before publication so dependency identities agree. Dependency
resolution is not audit/test success; required hosted checks remain mandatory,
with no ignored advisory or weakened validation requirement.

## CPU companion and pre-inference startup custody

Both local executable pins are frozen and verified with native-format, owner,
mode, single-link, bounded-size and SHA-256 checks. Setup verifies the optional
CPU companion before replacing its private binding; no shared policy path or
implicit executable discovery selects it. An absent ELF interpreter or empty
exit 127 can select only an explicitly pinned CPU companion, before a model
request is supplied. Typed hardware-only startup failures may select the same
worker's CPU path. Malformed capability reports, other exits/signals, timeout,
compute failure and negative/abstaining/malformed inference remain non-ready.
Attempt phase/runtime hashes distinguish startup from inference. A registered
native executable remains operator-trusted code; headers and self-reports are
not independent build provenance, dispatch, numerical or calibration evidence.

## Supplemental Rust worker verification

Supplemental Rust-worker proof preserves source-CI authority. It cannot execute
before a complete strict source verdict, replace that graph, import caller receipts
or authorize its own controller adoption. Current-source configuration, committed
manifest/lock, immutable snapshot, measured installed tools and fresh target reads
bind execution. Accepted recipes cannot be omitted or rewritten by candidate
policy. Typed host authorization remains required for both tool probes and checks.
Only fixed read-only xcrun/xcode-select probes are added; compiler execution,
developer-directory changes, arbitrary tools and extra probe arguments are rejected
by that capability. Actual Cargo execution uses the existing proof-exec boundary.

Native execution uses fresh private tool state and no ambient credentials or PATH
inheritance. This remains the existing reviewed-source model, not an OS sandbox
against malicious build scripts sharing the account. SDK metadata/tool hashes do
not attest all dynamic libraries, driver state or GPU behavior. Private output
objects retain existing permission/link defenses and byte bounds. A worker's
successful exit or self-reported backend cannot by itself establish model parity,
calibration, physical dispatch or publication authority.

### Fixture alias custody (#1457)

The reviewed fixture exception permits only a fixed source path and literal `target.txt` link payload with a separately measured regular file under the same fixture directory. It does not follow a caller-selected path, permit chains, accept a symlink target, skip sensitivity scanning or bypass denied paths. Committed, staged and working material must each satisfy its relevant alias/target checks, preventing a valid working link from laundering a malicious staged or committed link. Existing independent identity remeasurement, source immutability, private scratch, process and byte budgets remain required. This follows the existing reviewed toolchain-alias trust model; it is not an OS sandbox against concurrent malicious filesystem mutation or candidate code.

GPU one-shot ownership consumes the entire model before inference and discards it after synchronized completion, including failures, avoiding unsupported CUDA-only global reset and any uncleared-state reuse. The worker does not expose a reusable cross-request cache. The independent collector preserves every phase error and returns nonzero unless all required phases pass; malformed or missing private receipts fail closed. Sharing the strict typed CPU retry classifier with diagnostics adds no gate authority: inference errors, ordinary abstention, malformed IPC, stale assets or disabled fallback still cannot authorize another attempt. Real alternate-API unavailability in a diagnostic is not evidence that a working preferred GPU failed or that the full kernel publication/custody protocol ran.

### Public diagnostics and semantic evidence limits

The historical completed76 validation exposed false-ready outcomes against proxy labels and unexecuted/token-overflow cases on both backends. Those failed results remain preserved under their original criterion, which was superseded by the explicitly approved functional delivery scope in #1445/#1460; they are not passing accuracy evidence or a revived statistical publication prerequisite. The reference's zero-memory omission is repaired from independently pinned specification/config and own scalar block outputs, with analytic anchors rather than candidate-derived expected values. Shared authorship/parser/weights and512-token scope still limit independence. Actual CUDA-unavailable-to-CPU component execution does not establish preferred-Metal failure or full production custody/fallback routing. All raw numeric inputs and receipts remain private outside Git.

Public provider metadata and logs may diagnose a failed bootstrap without credentials. They remain untrusted diagnostic content: reading a sibling success or downloading a failure log cannot import a passed observation, alter the required graph or grant publication. A pre-parser helper launch failure establishes no source-test or native execution. Provider recovery must preserve failed history and bind the next real execution to the exact ordinary branch candidate. No authentication state, raw machine logs or model inputs belong in Git.

## Immutable configuration bootstrap trust boundary

The installed controller independently pins accepted CI carrier bytes. This PR
does not change those actions or replace their execution with an unmerged
controller. A diagnostic Rust parser migration was prepared privately but is
not activated or counted as current production proof. Existing immutable source
context and accepted executor checks remain authoritative. New actual-command
release tests execute the Rust candidate in owned temporary repositories, keep
session credentials outside Git, and distinguish bounded project prerequisites
from full publication readiness.

## Dependency advisory remediation

The separate native worker pins Parquet 59.3.1, whose reader no longer depends
on Thrift. This removes the Thrift 0.17.0 dependency reported by Dependabot #4
(GHSA-2f9f-gq7v-9h6m), rather than suppressing or dismissing the advisory.
Maintained Parquet 57/58 releases still require the affected dependency. The
existing pinned corpus size/hash checks and reader remain the execution boundary;
dependency resolution alone does not prove successful corpus decoding or model
execution. The model, tokenizer, engine, calibration and Git runtime pins and
numerical tolerances are preserved.

Scientific collection test fixtures explicitly request owner-only directory
permissions at creation instead of depending on the invoking shell's umask.
Production collection ownership/permission and unsafe-link checks are unchanged;
a public-directory regression verifies both creation and loading fail closed.

Compatible rustls-webpki 0.103.16 and webpki-roots 1.0.10 updates in the root and
worker locks address RUSTSEC-2026-0382 and RUSTSEC-2026-0381. Bazel metadata is
regenerated from the normal root Cargo lock and checked in strict lockfile mode.
Required hosted dependency checks and full validation still govern publication;
neither a lock update nor a public CI log is a passing receipt. Prior failed
validation and provider bootstrap/metadata rate-limit errors remain recorded.

The runtime, build, and test dependency declarations require serde_json 1.0.157
or later for the upstream fixes to RUSTSEC-2026-0649 and RUSTSEC-2026-0650.
The Cargo and Bazel lockfiles resolve the patched dependency for source builds.

## Approved ownership recovery

Handoff resolves policy from the actual caller, never from the optional expected
owner or intended receiver. A basic caller cannot acquire operator authority by
putting an operator label in either field. The transactional handoff gate uses
the same existing local cooperative operator trust interpretation as the broker;
other task operations and stored trust levels are unchanged. These role labels
are self-declared local authority, not OS authentication or remote credentials.

Cross-owner recovery requires explicit expected owner and an exact task-bound
live approval, consumed atomically on successful custody transfer. Prior owner,
actual actor, receiver and consumed approval IDs remain in the task event. Wrong,
expired, broad and already-consumed grants cannot authorize this recovery, and
failed preconditions do not consume authority. Dependency, lease, overlap and
completion-proof gates remain independently required. The new regressions are
unexecuted until official candidate validation succeeds.

Recovery never requires a human to execute Decapod beyond `decapod init`.
The AI agent/harness obtains the human decision and records its exact bounded
approval before acting under its already established authorized request identity.
Approval attribution does not elevate the executing caller; a harness must not
self-select a reserved role, promote its trust, or impersonate the previous owner
to evade a denial. Existing trust, exact-target single-use approval and custody
checks remain unchanged; this is an execution-contract correction, not new authority.

## Prompt context and HTTP diagnostics

The side-effect-free evaluator in `src/decapod/core/agent_eval.rs` distinguishes
an ordinary HTTP client reference from unsafe execution context: a read-only
public request in a diagnostic, API example or restored command history is not
itself a remote-execution finding. The original bytes remain the hashed subject,
and CLI responses never echo the prompt. Allowing inspection does not authorize
network access or command execution; those actions retain their normal gates.

This is a conservative common-marker detector, not a shell interpreter or a
semantic proof of benign intent. It inspects the entire prompt, including quoted,
fenced and historical material. Such labels grant no authority or exemption.
Known destructive/privileged actions, instruction overrides and credential
requests remain blocked. HTTP clients combined with shell execution, pipelines,
chained commands, process/command substitution, upload/authentication options,
credential headers and non-read-only request methods require review. File-output options are conservatively review-gated too: writing a fetched
program and invoking it on a later line must not escape detection merely because
the executable has an unfamiliar name. Ambiguous combinations may still require
review rather than silently suppressing evidence.

HTTP-specific context is bounded by inline-code and unquoted line boundaries;
every span is inspected, and adjacent shell operators and multiline substitutions
remain relevant across those boundaries. Quoted shell argument newlines remain
within the argument context. This prevents a prose semicolon after a closed
inline diagnostic, or an unrelated mention of Python/source, from inventing an
execution edge. It is deliberately not a general prose/shell grammar: unmarked
same-line prose and ambiguous shell syntax can still require review. Dynamic request arguments (shell command/process substitution, parameter
expansion and embedded backticks) are review-gated before lexical normalization
can erase their delimiters. This does not classify an arbitrary variable or
literal public query value as a known secret; it preserves uncertainty about
values that may be computed from local data. Dollar signs in prose outside a
closed inline diagnostic do not become request arguments. Existing whole-prompt
instruction/authority/destructive/credential markers remain intact.

HTTP options are classified through a narrow read-only allowlist, with
client-specific short flag meanings and existing method/header checks. Unknown
options request review rather than inheriting a benign classification: client
versions can add file-reading and opaque configuration features. Explicit static
`--url-query name=value` pairs are classified, but file-backed query arguments
are not. The [curl option contract](https://curl.se/docs/manpage.html#--url-query)
defines `name@filename` as file-backed input; attached header-file values and
variable/expanded-option mechanisms likewise remain review-gated. This bounded
classification deliberately does not promise a complete curl/wget interpreter.

`tests/unit/core/agent_eval_tests.rs` and `tests/agent_eval.rs` specify safe
report/history and adversarial combinations, including spacing, quoting and
escape variants. The public sanitized report is covered; the reporter's private
historical summary was not supplied and has not been reproduced. These authored
regressions require execution under full candidate validation before this change
can claim publication readiness.

The shared CI repair updates root Tokio from 1.52.3 to 1.53.3 for
RUSTSEC-2026-0386 and synchronizes its derived Bazel lock metadata. Both deltas
were reviewed and their exact before/after hashes verified locally; pinned Bazel
9.3 generated the shared metadata with the existing system JDK and normal TLS.
No required graph, trust, model, or execution policy changes. This dependency
repair is not runtime proof: the prompt-gate candidate still requires fresh full
validation against its exact published commit.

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

## Historical gap observations do not confer authority

History inspection is read-only and remains reachable without claiming a task.
Recording recovery is a governed mutation in the current actor's verified
checkout, not an administrator capability. It cannot authorize an exception,
replace a prior checkpoint, alter another actor's task, or certify earlier
history. It requires a distinct workstream with source ancestry rooted in the
accepted target. Ordinary resolution retains a digest/reference to the archived
observation; it does not make the old missing checkpoint pass verification.
A human-intent reference or local core label is not independently verified
maintainer authority. Offline exception authorization and project-scoped database
maintenance need separate accepted contracts; Propodus #88 owns future connected
authority. No such capability is silently enabled here.

## Exceptional RBAC and self-verification custody

The main repository's `[governance.rbac]` configuration declares separate
default-deny permissions for reviewed task-journal repair and explicit local
validation exceptions. Invalid, oversized, absent, symlinked or ambiguously
resolved main policy fails closed. Audited operations record actor label,
reviewed rationale and configuration digest. `DECAPOD_AGENT_ID` and local
reserved actor labels remain cooperative assertions, not cryptographic human
or cloud authentication; protect policy edits through human review.

A validation exception leaves proof and publication readiness false, and
cannot supply `validate_passes`, bypass CI or authorize publication. The
Nix-wrapped verification path permits only the exact canonical currently
running executable, never arbitrary similarly named executables. Readiness
hash normalization strips only per-run IDs and evidence digests, preserving
material, policy, decision and blocker semantics. Laya requires explicit
post-proof configuration and cannot waive deterministic validation.

## Current model policy and private registration

`laya_readiness::verify_policy_acceptance` rejects candidate-side disablement or
repinning of accepted required Laya policy. Private registration version 2 uses
`decapod.laya-local-runtime.v2`; unsupported versions produce explicit setup
instructions and leave the record untouched. Native format, canonical path,
ownership, single-link, byte-size and digest checks remain enforced. Model setup
uses bounded credential-free public asset transport. Opaque user configuration
extensions survive refresh but cannot enable evaluation or grant authority.

## Explicit managed project routing

The private project record is a routing cache, never authorization. Every selected route checks current server account/project status before a native operation, and the native operation independently authorizes membership/grant/assignment and current session. Forged metadata, account switches and denied references cannot silently select a different project or SQLite. The auxiliary file uses private no-follow regular-file checks, exact custody binding, bounded decoding and atomic durable replacement under the credential lock. A rejected data bearer is compared under the original Git checkout custody scope, even when the data route uses a managed project reference.

The resolved native project also supplies the repository field of newly created tasks. Before the first possible write dispatch, the existing machine-private todo operation journal atomically binds the operation to a digest of its resolved service/project route. Preflight login and initial project selection retain the same operation ID; subsequent selection changes cannot replay an uncertain or successful write into another project. Older unknown records remain bound to their original canonical repository semantics. The real PostgreSQL consumer exposed the former Git-label write mismatch; that failed candidate supplies no successful native proof.

## Versioned cloud mutation receipts

Operation-route binding must survive clients of different releases. Versioned receipt envelopes reject older array-only writers before dispatch, while the stable lock serializes migration with older in-flight writes. Both record count and actual encoded bytes are bounded before atomic replacement; an upgrade that would exceed the byte cap preserves the original evidence instead of truncating it.

## Canonical terminal rule context and proof-backed completion custody

Terminal rule evaluation (`core/validation_rules.rs::evaluate_terminal_rules`) derives `task_type` and `git_ref` from verified trajectory/branch task identities and canonical `refs/heads/<branch>` names without creating or mutating `.decapod/data` SQLite state. Plural store categories (`features`, `bugs`, `tests`) normalize to the built-in rule vocabulary (`feature`, `bugfix`, `test`) so pre-execution and publication scope/custody/evidence rules cannot be bypassed by category naming differences, while unmapped administrative categories fall back to `None` so `task_types`-scoped constitutional rules remain enforced. Undeclared workunits never block ordinary first-validation bootstrap, whereas any durably declared workunit remains fail-closed (`TERMINAL_WORKUNIT_UNPROVEN` or `UNVERIFIED_COMPLETION`) until its checkpointed execution binding and required proof-plan gates pass.

## PR 1666: accepted v0.143.2 source integration

Header parsing is bounded and accepts only unambiguous numeric quota hints from verified HTTP200 transport responses. A quota hint authenticates no evidence and authorizes no fallback identity. Exact repository/candidate/target and provenance checks remain necessary.

## PR1666 current-master integration

Preserve exact source/base checks, public-reader denial, final remote binding verification and accepted path/custody gates. GitHub PR metadata must identify the actual master tip before a fresh event is emitted. A successful process or historical test does not establish current independent readiness.

## PR1663 integrated storage behavior

Missing components, corrupt references, incompatible readers/writers and unauthorized custody must remain rejected. Storage migration1200 and format-v2 behavior stay confined to source and hosted disposable fixtures during this update. No direct machine datastore edit or candidate migration is authorized.

## PR 1662: accepted v0.143.2 source integration

Do not delete lock sidecars, signal foreign processes, steal claims, replay ambiguous writes or infer cloud privilege from local actor labels. Backup destinations and audit output remain bounded and confined. Default denial and accepted-policy revision checks survive integration with current master.

## PR1662 current-master preparation

Worktree policy edits cannot self-grant capabilities. db.recover remains owner-only and cloud authority fails closed when it cannot be authenticated. Retain non-destructive lock diagnosis, current-process-only release and confined backups. Coordination receipts are not independent acceptance proof.

## Bounded independent collection (#1573)

Only successful bounded quota headers affect polling. Denied requests remain
denials: there is no automatic alternate identity, authenticated fallback or
provider substitution. Hints cannot extend the deadline, erase cancellation,
authorize an endpoint or manufacture an execution receipt. Preserved real
complete collection on1658 does not silently complete this separate task.

## Required native dependencies cannot silently pass (#1568)

The required maintenance test helper now fails when native SQLite is missing;
it cannot return without running a purported integrity/backup/recovery check.
Governed fixture children remove inherited provider identity and diagnostic skip
flags and disable optional container claim startup. They retain real session,
task, workspace and custody admission. The parent job/provider context is never
mutated. Cloud principal environment spoofing remains a denial case, not a grant;
merged Propodus authority groundwork does not prove Decapod hosted consumption.

## SDK 0.16.1 authority and budget boundary (#1667)

The latest non-yanked registry artifact is pinned by checksum in Cargo and Bazel.
The SDK keeps transport/resource bounds distinct from application authorization.
No uncertain mutation is replayed by this upgrade, no cloud denial selects local
SQLite, and no connector feature grants repository policy or subscription access.
The existing Quinn protocol floor and storage features remain required. Native
fixtures and offline Supabase checks do not establish hosted deployment assurance.
Historical oversized-row tests construct corruption inside disposable SQLite
instead of evading the smaller SDK parameter-cell budget; the kernel's original
oversized-reader rejection remains asserted.

## Diagnostic variables never confer acceptance (#1659)

An unrestricted caller may select diagnostics but cannot use those flags to
obtain a full readiness or verified-completion observation through supported
current interfaces. The shared runtime denies before execution; publication and
completion also guard cached/historical admission. Existing successful evidence
is preserved as history, not rewritten into failure. New applicability still
requires current source, policy, task and custody checks.

Broker context treats diagnostic flags as caller-scoped values, removing prior
worker values before application. The originating local validated-completion
command rejects overrides before transport. These are kernel operation-boundary
guarantees, not OS filesystem isolation or a remote forge merge restriction.
Forged workunit declarations without overrides remain separately tracked by1660;
this change does not claim to discharge that independent proof obligation.

## Candidate repinning is not accepted policy (#1658)

The accepted target's local proof requirements remain authoritative even when a
candidate supplies a valid new digest for different commands, execution inputs
or coverage. `repository_profile::preserve_accepted` rejects those replacements
before selection; required failures cannot disappear through candidate review.
Accepted external limitations cannot become unsupported local-equivalence claims.

The regression boundary uses real Git targets and native subprocess checks,
including a replacement command that only prints claimed success. These tests
exercise kernel admission; a model refusal or a predetermined provider error
would not establish the guarantee. Accepted-target observation and the configured
executor remain trust roots. This repair does not claim OS isolation from an
unrestricted agent or add authenticated cloud authority.

### Hosted source-check substitution control

Buildkite9472 on candidate059dec1b actually returned local `ready=true` and
`proof_ready=true` after a candidate corrupted source, replaced its inventoried
check script with a success-printing script and repinned the source digest.
Command-only preservation was insufficient. The runtime now also preserves the
accepted local source-definition digest before selection. The failed observation
remains historical; fresh hosted execution must establish the repair. This is a
local-readiness finding, not evidence of bypassing an independent remote merge
service or of OS isolation from an unrestricted producer.

## Workunit producer and consumer boundary (#1660)

Missing, altered, contradictory, unbound or stale canonical observations cannot
be applied through supported workunit acceptance/completion/publication consumers.
The verifier rechecks candidate/base/material/policy/tool/input identities, live
task custody and durable workunit projection. Fresh complete terminal observation
is distinct from a previously declared success, avoiding a first-proof cycle.
History is retained after invalidation. Local hashes and a shared-UID datastore
are not an authenticated independent security domain; unrestricted direct SQL or
filesystem mutation requires separate isolation/enforcement. No signature, cloud
identity, arbitrary filesystem prevention or remote merge authority is asserted.

VERIFIED append and idempotent replay fence the canonical task checkpoint and
active lease on the same connection as workunit commit. A separately initialized
workspace workunit database cannot claim atomic acceptance against the parent
canonical task/proof store: WORKUNIT_PROOF_ATOMIC_DOMAIN_UNSUPPORTED blocks that
path. Its compatible migration/convergence remains unresolved. Tests exercise
the actual producer, owned task mutation and append boundary; hosted results
remain pending. Canonical task obligations cannot be replaced by a weaker
workunit declaration.

## Preserved uncertain legacy authority (#1657)

A placeholder decision uses no content timestamps and follows no symlink. Any
nonzero content, nonregular object, sidecar or unreadable/uncertain metadata is
not proof of emptiness. Journaled canonical authority cannot implicitly import
or delete that source. Real-journal regressions preserve logical digest/custody
and original input bytes across repeated reconciliation. This is no OS-level
filesystem isolation or permission to replay an unknown broker mutation; general
nonempty recovery remains unresolved and hosted proof is pending.

## Explicit legacy retirement trust boundary (#1657)

`legacy_todo_recovery::run` rejects cloud authority instead of falling back to
local recovery. Apply uses the existing strict local session verifier and the
canonical main-repository RBAC reader's distinct default-deny permission.
Candidate-worktree policy cannot grant physical retirement. Bounded no-follow
file reads bind SHA-256, device/inode, owner/group and mode; unknown links,
nonregular objects, unsafe ancestry and live SQLite sidecars block recovery.
Only the receipt-bound source/archive pair may temporarily have two hard links;
the shared state-file safety policy is unchanged.

A kernel-produced preparation is durable before archival; archive content and
identity are rechecked before unlink, then canonical bytes are checked again.
Corrupt or substituted receipts cannot supply missing task proof. Hashes detect
binding mismatch but do not authenticate local history. An unrestricted same-UID
agent or host administrator can still edit local files/session/policy; this
protocol provides no independent OS isolation or remote publication authority.
Stale prepared inputs require operator investigation; V1 has no automatic abort,
policy supersession or generalized historical-row reconciliation path.

## Nix publication ownership after squash releases (#1626)

Release subjects request packaging only within the existing accepted protected
workflow. Squash/linear support does not turn a PR title, candidate report or
local result into publication authority. The owner keeps empty token permissions,
anonymous exact-SHA fetch, native GitHub-hosted runner and protected-master push
requirements. Imported/self-hosted runners, PR/manual events, non-release
subjects and unsupported parent shapes cannot make that owner publish.

Cachix credentials remain scoped to the separate publisher after successful
locked packaging and smoke/reproducibility checks. Fixture URL rewrites apply
only to test child processes and contact a local Git repository. They neither
exercise real secrets nor prove actual native cache publication.

## Canonical local Git proof (#1069)

Canonical local proof shares the OS user trust domain with source, policy, tools and SQLite; it is not cryptographic authentication or OS isolation. The local authority is accepted on canonical Git rather than supplied by a candidate report, and cannot act as cloud/forge identity. Target reads disable ambient Git redirects, transport and replacement objects. Material/policy/target changes invalidate applicability without rewriting historical success. Supported forge publication rejects local-only authority; unrestricted shell/Git remains outside that enforcement boundary. No keys, credentials or machine-local logs belong in tracked state.

## Merge reconciliation fail-closed proof boundary (#1780)

`core::governance_document::reconcile_merge` enforces three invariants to prevent
Git merge reconciliation from laundering invalid or partial proof:
1. **Immutable parent authority**: Inputs come exclusively from `HEAD`,
   `MERGE_HEAD`, and `merge-base --all` blobs with graft and replace-object
   protections; corrupted or tampered working-tree `.decapod/governance.json`
   files outside an active Git merge (`MERGE_HEAD` absent) are rejected with
   `GOVERNANCE_MERGE_NOT_IN_PROGRESS`.
2. **Non-promotion of proof**: Merging a branch with failed or missing checks
   retains every failed check and missing proof hook, forces `proof_status` and
   `verdicts` recomputation via `TrajectoryArtifact::with_recomputed_hash()`, and
   strips stale `validation` receipts whenever trajectory or validation state
   changes. Contradictory statuses for the same named check fail closed with
   `GOVERNANCE_MERGE_PROOF_CONFLICT`.
3. **Authority disambiguation**: Unaccepted distinct workstreams (`change.id`
   mismatch where `MERGE_HEAD` is not an ancestor of the accepted `target_base`
   ref), conflicting `target_base` or `base_commit` values, or conflicting
   non-additive edits fail closed with `GOVERNANCE_MERGE_AUTHORITY_CONFLICT`.
   Full merge-commit checkpoint verification (`verify-checkpoints`) remains
   independently enforced after committing the merge.

## Per-platform execution selection boundary (#1736)

`repo.pr-readiness.v1` per-platform execution entries (`RepositoryExecution::platforms` / `PlatformExecution`) preserve fail-closed `#[serde(deny_unknown_fields)]` schema strictness, reject ambient `PATH` resolution, relative paths, mixed top-level/per-platform declarations, and uncanonical or unsupported platform keys, and bind every declared platform alternative into `command_contract_digest` and `preserve_accepted` (`ACCEPTED_REPOSITORY_CONTRACT_CHANGED`). Candidate additions, removals, or edits to any platform table—including non-host platforms—cannot self-approve and remain rejected until independently accepted on the target (tracked separately from policy migration in #1738). At host selection and execution time (`RepositoryExecution::resolve_for_platform`, `repository_host::select_commands_for_platform`, `native_proof::validate_invocation`), only the current host platform's reviewed executable and `toolchain_files` are selected, checked for canonical host binary format, and byte-measured before and after execution; missing or unsupported host platforms fail closed without fallback.

## Compact storage v2 downgrade boundary (#1739)

Compatibility-aware evaluators below `0.144.2` (`0.141.0`, `0.143.2`, `0.144.1`) fail closed with `STORAGE_FORMAT_INCOMPATIBLE` against both newly initialized and restamped v2 datastores, and `core::events` read/write paths enforce `check_read_compatibility` / `check_storage_format_compatibility` before accessing event rows. Already-released `0.141.0..0.144.1` binaries shipped prior to PR #1663 without `meta.storage.*` compatibility checks and share `TODO_SCHEMA_VERSION = 18` and `events` SQLite DDL with `0.144.2..0.148.13`; metadata checks alone cannot force those historical binaries to reject a v2 store without breaking `>= 0.144.2` compatibility. Deterministic offline tests in `tests/datastore_relational_compaction.rs` and `tests/datastore_contract.rs` verify version floors, restamping, and lossless `_ce_v1` reconstruction without network or external binary execution.

## Fail-closed broker orphan acknowledgment (#1783)

`prepare_repair_with_probe` and `assess_writer_liveness` (`src/decapod/core/broker.rs`) enforce fail-closed orphan repair boundaries against reused PIDs, cross-host shared storage, and historical provenance-free audit entries. Confirmed active writers (matching boot/host/PID-namespace, live PID, and matching `writer_start_id`) are unconditionally refused in both preview and `--apply`, even when `--acknowledge-unknown-writer` is supplied.

Legacy provenance-free `pending` events, partial provenance lacking `writer_start_id` or `writer_boot_id`, cross-host boot mismatches, mismatched Linux PID namespaces, and uninspectable processes (`ProcessProbe::Unverifiable`) resolve to `WriterLiveness::Unknown` with `human_review_required = true`. Silent `broker repair --apply` is refused for all `Unknown` cases; applying requires explicit human review via `--acknowledge-unknown-writer`, records `writer_liveness`, `human_review_required`, and `acknowledge_unknown_writer` on the `"abandoned"` audit entry, preserves `original_outcome = "unknown"`, and remains gated by `control.mutate` policy and session checks.

## Actor custody enforcement and unknown-claim recovery (#1737)

`core::authoring::is_missing_or_unknown_actor` and
`core::authoring::authoring_actor_required_error` close the `"unknown"` / empty
actor bypass across task claiming, lease lifecycle (`renew`, `yield`), explicit
owner assignment, mentor reflection custody (`core::mentor::reflection::custody`),
and workspace provisioning (`workspace::ensure_workspace` for both CLI and RPC).
Failing closed at entry prevents `"unknown"` locks and unowned `agent/unknown/*`
coordination todos or worktrees from being created.

Recovery of legacy `assigned_to == "unknown"` claims is narrowly bounded:
`claim_task_with_lease` and `claim_branch_scoped_open_tasks` allow an explicit
real `DECAPOD_AGENT_ID` to adopt an `"unknown"` task only when
`core::authoring::has_real_actor_checkout_custody` and
`has_other_real_primary_owner` are both false. Tasks bound in `authoring_bindings`
to a real actor, holding another real primary owner, or actively claimed by a
real actor fail closed (`status: "conflict"` / `WORKSPACE_BRANCH_TODO_CLAIM_CONFLICT`).

## Acceptance presentation boundary (#1757)
The read-only flight-recorder acceptance exporter neither executes agent work
nor modifies kernel verdicts. It rejects sibling-file escapes, symlinks, altered
digests and unsafe public text. Raw tool arguments, reasoning, local paths,
credentials and environment stay private. Only reviewed objective text and
allowlisted facts are emitted. Host source labels are assertions, not producer
authentication; uncaptured unrestricted shell/forge activity remains unknown.
Wrong subjects, incomplete checks, missing custody, controller-only repair,
interventions and created-but-not-admitted PRs cannot become autonomous success.

## Fail-closed host attribution
Missing provider-requested tool identities and kernel calls outside an actual in-flight bash interval prevent an autonomous-admission classification. Express these rejection conditions directly, without lint exceptions or weakening missing-input behavior. Source CI must pass both the mandatory core/library regression owner and lint before publication.

## Candidate repinning and governed policy transitions (#1658, #1738)

The accepted target's local proof requirements remain authoritative even when a
candidate supplies a valid new digest for different commands, execution inputs,
coverage, or source inventory. `repository_profile::verify_accepted_transition`
and the built-in `decapod.policy.accepted_repository_contract` kernel rule
(`RuleAuthority::KernelInvariant`, `EvaluationPhase::PreExecution`,
`RuleSeverity::Critical`, `autonomous_remediation_permitted = false`) reject
unapproved replacements before execution selection; required failures cannot
disappear through candidate review or `governance.json` plan prose.

Legitimate `repo.pr-readiness.v1` transitions reuse Decapod's existing
`"policy.control"`-gated approval ledger (`src/decapod/plugins/policy.rs`,
`PolicyCommand::Approve` / `PolicyCommand::Revoke`). `PolicyCommand::Approve`
unconditionally enforces `core` trust for `"policy.control"` and rejects
`"unknown"` or empty `--actor` labels and malformed transition IDs. Approvals
are stored in the canonical main `.decapod/data` datastore (`decapod.db`, never
a worktree-local copy), carry bounded lifetimes (`expires_at` required), and
bind to the 64-hex-character `repo_policy_transition_id` covering exact
`(accepted_base_sha, candidate_head_sha, accepted_sources_digest,
candidate_sources_digest, accepted_commands_digest, candidate_commands_digest)`
under scope `"repo.pr-readiness.v1"`. Missing, unauthorized, wrong-scope,
expired, revoked, or stale approvals fail closed with
`ACCEPTED_REPOSITORY_CONTRACT_CHANGED`, and downgrading `decapod.pr-readiness.v1`
remains unconditionally blocked with `REQUIRED_PROFILE_DOWNGRADE`. The
consumer regression commits both profiles in separate Git revisions, records an
approval for that exact transition, and checks that the runtime refuses it
before selecting commands. Local cooperative actor labels and host-local SQLite
retain their shared-UID trust
boundary and do not claim cryptographic identity or OS sandboxing.

The regression boundary uses real Git targets and native subprocess checks,
including a replacement command that only prints claimed success. These tests
exercise kernel admission; a model refusal or a predetermined provider error
would not establish the guarantee. Accepted-target observation and the configured
executor remain trust roots. This repair does not claim OS isolation from an
unrestricted agent or add authenticated cloud authority.

### Hosted source-check substitution control

Buildkite9472 on candidate059dec1b actually returned local `ready=true` and
`proof_ready=true` after a candidate corrupted source, replaced its inventoried
check script with a success-printing script and repinned the source digest.
Command-only preservation was insufficient. The runtime now also preserves the
accepted local source-definition digest before selection. The failed observation
remains historical; fresh hosted execution must establish the repair. This is a
local-readiness finding, not evidence of bypassing an independent remote merge
service or of OS isolation from an unrestricted producer.

## Diagnostic trust and redaction (#1071)

Workspace diagnosis treats proposed config and binding overrides as candidate
material. Only the existing policy resolver supplies accepted authority,
with its local assurance level visible. Raw parser and transport errors,
credential values, and task intent text stay out of the diagnostic. Current
forge checks alone cannot establish Decapod admission.

## Source development release boundary

Strict workbranch readiness can recover an existing source review from
version-only transitions in the accepted first-parent history. The candidate
must inherit both accepted Cargo files and the accepted review declaration.
Any change to dependencies or the measured workflow and check inventory still
requires independent reconciliation.

Preserving canonical source entrypoint metadata is conditional on the existing repository/origin/ancestry/template proof, not a configuration flag or caller-computed digest alone. The release verifier additionally compares the current entrypoint to the immutable classified head. This prevents a valid-looking replacement version from gaining authority during refresh. Existing exact current manifest, Dockerfile, source/configuration inventory and staged-edit checks remain enforced. The regression uses the existing published-root source fixture and includes header replacement, payload tampering and foreign-origin refusals; successful CI execution remains distinct from test registration.

The full Supabase-enabled library execution caught a test-fixture identity omission: the release-version helper must retain the canonical Cargo package repository field when it reuses the existing published-root source fixture. The correction changes fixture construction only; origin, ungrafted ancestry, committed template and immutable entrypoint checks remain strict. Prior failed candidate eee794ba and actual job136182283538 remain preserved.

Release projection integrity and retained observer-run completeness are separate proof surfaces. A successful version-only comparison cannot turn missing run boundaries or incomplete tool observation into an autonomous-admission claim; the existing acceptance observer retains that judgment. Preserving source-entrypoint versions grants no observation coverage.

## Decoder differential falsifiers and authority limits

Actual official0.153.2 rejected an unpaired surrogate that the prior Python decoder accepted; the prior independent decoder also accepted excessive nesting and overflowing integer tokens. The correction narrows that independent consumer to the existing native boundary. Positive twins preserve valid surrogate pairs, escaped control characters, distinct Unicode keys, finite large numbers and boundary-sized nesting. Malformed vectors must fail before project/session startup, with the specific JSON refusal rather than an unrelated initialization error. Diagnostic conformance reports identify actual consumers and inputs but do not authenticate an independent host, current proof, human consent, replay protection or cross-tenant authority. Those original campaign obligations remain open.

The encoding profile and independently retained agent-run coverage remain separate. Matching decoder reasons proves only the declared raw-input interpretation scope; it cannot substitute for required run boundaries, tool observations or the actual agent closing event. Missing observer coverage remains unknown even after every encoding vector passes.

The independent JSON encoding vectors remain a bounded parser compatibility check alongside accepted recorded-instruction readiness in `src/decapod/plan_governance.rs`. Agreement on Unicode, finite numbers, duplicate keys and nesting cannot converge unresolved instructions, satisfy spec review, or confer current publication authority.

## Release-only inventory qualification and publication privacy controls (#1838)

- **Fail-closed release-only boundary (`src/decapod/core/repository_profile.rs`)**: `qualifies_release_only_inventory_transition` never waives command/execution/coverage review (`commands_preserved` and exact `reviewed_commands_digest` equality remain required) and never permits candidate-authored edits to `Cargo.toml`, `Cargo.lock`, workflows, or other inventoried sources. Both line-level exact-diff checks and `toml::Value` AST roundtrips verify that only `[package].version` (`new > old` strict SemVer `X.Y.Z`) and the root `[[package]]` entry in `Cargo.lock` (with no `source` or `checksum`) changed between the bounded first-parent ancestor and `accepted_base_sha`. Any deviation, downgrade, dependency change, workflow edit, missing ancestor, or symlink/size-cap violation fails closed to `ACCEPTED_REPOSITORY_CONTRACT_CHANGED`.
- **Redacted public-boundary privacy lint (`src/decapod/core/validation_runtime/publication_privacy.rs`, `src/decapod/core/effective_grant.rs`)**: Local deny rules in private `.decapod/data/publication-deny.txt` (enforced via `fs_permissions::open_private_file`) and repo-configured `[governance].publication_deny_identifiers` (protected against candidate removal in `effective_grant.rs`) are matched literally against commit messages and non-deletion diffs. Findings fail closed with `PUBLICATION_PRIVATE_IDENTIFIER` referencing only the rule index/line and never echoing the matched secret/identifier back into logs.
- **Headless hypervisor boundary (`src/decapod/plugins/container.rs`)**: `start_podman_machine_quietly` scrubs `PODMAN_LOG_LEVEL` and `CONTAINERS_LOG_LEVEL` and rejects `--log-level=debug`/`--log-level=trace`/`--gui` so automatic workspace/validation startup cannot spawn a `vfkit` GUI window or steal desktop focus on macOS (#1417).

## Wave 7 Shard A Security & Custody Boundaries (#1047, #1134, #1388, #1573, #1626, #1890)

- **Fail-closed pre-build and shard aggregation gates (`assets/tools/source_ci/pre-build-validate.sh`, `assets/tools/source_ci/shard-status.sh`)**: Missing/tampered entrypoint or living-spec SHA-256 hashes terminate CI prior to build execution; shard aggregators (`Tests (core)`, `Tests (cli)`) reject skipped, cancelled, or failed prerequisites/shards.
- **Governed automation custody (`assets/tools/docs_autosync_governed.sh`)**: Scheduled docs sync never force-pushes, never skips exact-material checkpoints, verifies `govern artifacts verify-checkpoints --publication-material` before pushing, and fails closed with a drift report on concurrent branch movement or verification failure.
- **In-process ETag validation (`src/decapod/core/snapshot_provider/mod.rs`)**: ETag headers are strictly validated as printable ASCII (length 2..=256, single header, no CR/LF) to prevent header injection; the validator map is strictly in-process (max 64 entries, never persisted), always performs live TLS revalidation, and fails closed on unexpected HTTP 304 without prior ETag.
- **Native-only Cachix tag publication (`.github/workflows/nix-flake.yml`)**: `publication-owner` restricts SemVer `refs/tags/v*` publication to `github-hosted` native Actions runners with non-Buildkite identity and valid 1-parent or 2-parent `chore: release v*` commits, keeping `secrets.CACHIX_AUTH_TOKEN` isolated to the single `publish` job.

## Guarantee-to-Enforcement Binding & Cloud Proof Receipt Validation (#1964)

- **Fail-closed Cloud proof receipt validation (`src/decapod/core/cloud_proof.rs`)**: `submit_capture`, `submit_verify`, `submit_admit_or_publish`, `submit_retire_historical`, and `reconcile_operation_after_unknown` share `execute_proof_transition` and validate `version`, `profile`, lifecycle `state`/`status`, `operation_id`, `attestation_id`, `fingerprint`, `candidate` (`commit`/`tree`), `accepted_target.commit`, `policy_digest`, `task_revision`, `fencing_generation`, and `verified_evidence_digest`, refusing privilege-escalation flags (`forge_merge_authority = true`, or `acceptance_supported`/`publication_eligible = true` on `capture`/`verify`/`admit`). An authenticated HTTP `200` receipt for the wrong subject or stale digest fails closed with `CLOUD_PROOF_RECEIPT_INVALID`.
- **Cross-layer claim matrix & drift gate (`docs/security-assurance-matrix.md`, `tests/security_guarantee_assurance_1964.rs`)**: Maps published security/correctness claims across `README.md`, `SECURITY.md`, `docs/trust-and-egress-inventory.md`, `docs/publication-admission-acceptance.md`, `docs/book/src/reference/cloud-projects.md`, and `bindings/typescript/README.md` to exact enforcement components, evidence paths, and residual assumptions (`proven_for_exact_subject`, `trusted_assertion`, `conditional`, `not_proven`, `unsupported`), prohibiting unqualified absolute claims (`unspoofable`, `100% guaranteed`, unqualified `zero telemetry`).
- **Mutation coverage extension (`tests/security_guarantee_assurance_1964.rs`)**: Preserves `#1795` intact and adds isolated single-fault mutation detection across uncovered boundaries `RULE-APPROVAL-006` (`governed_transition::admit`), `RULE-CLOUD-PROOF-008` (`cloud_proof::assert_candidate_acceptance_envelope`), `RULE-HTTP-READONLY-009` (`http_transport::read_only_only`), `RULE-SIGNER-ORIGIN-010` (`container_signer::extract_origin_relative_path` rejecting origin suffix/port/userinfo/fragment/path smuggling), and `RULE-HTTP-AUTH-011` (`http_transport::handle_single_connection` bearer token gate covered end-to-end via `slow_and_unauthorized_peers_fail_closed_within_timeout`).

- **Whole-source egress & Cloud revocation boundary (`src/decapod/core/model_assets.rs`, `tests/trust_egress_gate.rs`)**: Enforces `validate_egress_url` on `download_public_asset`, scans every non-test file under `src/decapod/` against `DECLARED_EGRESS_CHANNELS` and `docs/trust-and-egress-inventory.md`, and exercises `DECAPOD_CHECK_LATEST` and `backend = "cloud"` -> `cloud logout` + `backend = "local"` revocation against a live loopback trap (`#1944`).

## Human Signer Isolation, Mixed-Attempt Custody, and Dual-Root Anti-Weakening Invariants (#2867-#2871)

- **No agent self-enrollment or agent-session signing (`#2867`)**: `init_maintainer_ed25519_signer` refuses execution whenever `DECAPOD_AGENT_ID` is non-empty or `--key-id` matches an agent handle (`MAINTAINER_SIGNER_AGENT_CALLER_DENIED`), refuses key outputs inside the repository checkout or `.git` common dir (`MAINTAINER_SIGNER_UNSAFE_KEY_PATH`), and writes PKCS#8 DER keys atomically with `0600` (`O_NOFOLLOW`). `sign_contract_transition_envelope` enforces the expanded `is_disallowed_agent_principal_handle` blocklist (catching agent prefixes, suffixes `-agent`/`_agent`/`-bot`/`_bot`, and AI tool prefixes).
- **Anti-self-authorized advisory CI classification and mixed-attempt cryptographic custody (`#2870`)**:
  - `[proof].advisory_ci_jobs` is enforced against the accepted base commit (`ADVISORY_CI_JOBS_NOT_ACCEPTED`); a candidate PR cannot self-declare a failing job as advisory.
  - `classify_github_workflow_failure_with_policy` enforces `!required_job_names.contains(job.name())` AND verifies every job in `required_job_names` completed with `conclusion == "success"` before permitting `AdvisoryOnlyFlake`.
  - Mixed-attempt custody strictly requires `job.run_id == run.id`, `job.head_sha == run.head_sha`, `1 <= job.run_attempt <= run.run_attempt`, exact SHA-256 ZIP verification, and inner `preparation.json` / `execution.json` `run_attempt` parity (`verify_run` still enforces `r.run_attempt == s.run_attempt` to catch concurrent reruns mid-download).
- **Dual-root Pass 1 fail-closed exclusion guard (`#2871`)**: `overlay_accepted_base_verifiers` verifies via `git ls-tree -z accepted_base_sha -- <path>` that every path in `exclude_candidate_only_paths` is strictly absent from `accepted_base_sha` before removing it from the Pass 1 snapshot; no accepted-base test or production file can ever be excluded.
- **Sidecar validation history fail-closed custody (`#2868`)**: Sidecar `lookup_for_target` and `lookup_current_workunit` reject foreign-repo proofs, revoked/superseded records, mismatched task custody, target-only records in full workunit lookup, and Cloud-backed stores (`VALIDATION_HISTORY_BACKEND_UNSUPPORTED`).
- **Committed base disk reserve (`#2869`)**: Startup disk preflight reads `min_free_bytes` and `validate_headroom_bytes` strictly from the committed accepted base, preventing candidate branches from disabling the 32 GiB reserve.
- **Bounded non-interactive sidecar Git credential boundary (`#2874`)**: Forcing `GIT_TERMINAL_PROMPT=0` and `GCM_INTERACTIVE=never` per-child in `src/decapod/core/sidecar_state.rs` prevents headless/CI validation subprocesses from prompting on `/dev/tty` or hanging on unauthenticated remotes while keeping remote access errors classified fail-closed via `is_remote_access_denied_error`.
- **Truthful Darkmatter/Cloud backend attribution without local fallback (`#2875`)**: `todo_state::todo_backend_label` reports `"darkmatter"` strictly from verified `SidecarStateRepo::is_cloud_memoria()`, preserving fail-closed `DECAPOD_CLOUD_TEST_ORIGIN` loopback gating (`DECAPOD_TEST_MODE=1`) with zero silent local Git sidecar or SQLite fallback.
- **Pre-PR GitHub Issue approval boundary & PKCS#8 v1 validation (`#2882`, `#2867`)**: `verify_github_issue_comment_payload` rejects PRs masquerading as issues (`GITHUB_ISSUE_APPROVAL_IS_PR`), closed issues, cross-repository URLs, bots (`user.type != "User"`), agent-handle logins (`is_disallowed_agent_principal_handle`), self-approval matching `requesting_agent`, unprivileged commenters (`permission` outside `ADMIN`/`MAINTAIN`/`WRITE`), missing/wrong `transition_id`, comments lacking explicit `approve`/`approved` intent or containing negation/revocation, later revocations by the same maintainer, expired timestamps, and network/API errors; `load_ed25519_pkcs8_keypair` restricts `from_pkcs8_maybe_unchecked` strictly to 48-byte PKCS#8 v1 DER followed by enrolled public-key verification so corrupted PKCS#8 v2 files still fail closed.

## Native cloud history (#2872)

An absent parent cannot start a new history. A native revision takes precedence over any legacy manifest with the same identifier. A failed native read propagates its error. Generation-bound writes reject stale observations after a ref is deleted and recreated. Only verified update receipts allow a successful publication result.

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- Security/policy/auth surfaces (47): `.config/build/cargo_inputs_policy.py`, `.github/workflows/security-audit.yml`, `src/decapod/core/agent_eval.rs`, `src/decapod/core/auth.rs`, `src/decapod/core/authoring.rs`, `src/decapod/core/capsule_policy.rs`, `src/decapod/core/cloud_ssh_auth.rs`, `src/decapod/core/compositional_authority.rs`, `src/decapod/core/enterprise_auth.rs`, `src/decapod/core/path_policy.rs`, `src/decapod/core/principal_authz.rs`, `src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/retrieval_attribution.rs`, `src/decapod/core/snapshot_provider/read_authorization.rs`, `src/decapod/core/trust_egress.rs`, `src/decapod/core/validation_runtime/snapshot/source_policy.rs`, (+31 more)
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `61378d093a751ccc30aac784befb09a5aec932ca39b3bccf6dd8a680234cee92`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (14 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (44 files), `bindings/` (9 files), `docs/` (4 files), `examples/` (1 files), `packages/` (4 files), `src/` (389 files), `tests/` (407 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->

## Standing Delivery Policy Isolation & Anti-Bypass Evidence Controls (`#1981`, `#1982`, `#1983`)

- **No candidate policy self-authorization (`src/decapod/lib.rs`, `src/decapod/core/validate.rs`, `src/decapod/core/effective_grant.rs`, `src/decapod/plan_governance.rs`)**:
  - Accepted governance sets `main_merge`, legacy `standing_pr_merge` and `require_human_pr_review`. Adding merge grants or dropping a required human review in the candidate fails validation with `POLICY_SELF_AUTHORIZATION_REJECTED` and effective grant resolution with `CandidatePolicyWideningRejected`. Agent PR delivery preserves forge approval rules, exact candidate and target validation, signatures and independent release gates (#2783).
- **Anti-shortcut proof & duty custody (`src/decapod/core/professional_defaults.rs`, `src/decapod/plan_governance.rs`)**:
  - `refine_duty_disposition` forbids dropping `ExplicitHumanRequest` obligations (`EXPLICIT_REQUEST_CANNOT_BE_DROPPED`), relabeling required duties as optional (`REQUIRED_TO_OPTIONAL_FORBIDDEN`), and unsupported `NonApplicableWithRationale` declarations; `evaluate_duty_coverage` enforces mechanically observed execution (`UNOBSERVED_AGENT_SUMMARY_ONLY`), failing-baseline/negative controls (`MISSING_NEGATIVE_CONTROL`), requested behavior coverage (`REQUESTED_BEHAVIOR_UNCOVERED`), non-vacuous assertions/test counts (`VACUOUS_OR_EMPTY_CHECK`), and fresh candidate/target/policy digests (`STALE_DUTY_EVIDENCE`).
- **Idempotent uncertain delivery recovery**: `UnknownPendingReadback`, `MergeRequested`, and `QueuedForMerge` require readback (`must_query_remote_first = true`) preserving exact `operation_id` and `pr_number` before retry, preventing duplicate PRs or blind mutation replay.

## Recovery Plan Non-Escalation & Uncertain-Effect Safety Controls (`#2011`)

- **Strict non-escalation invariant**: `MinimalRecoveryPlan.grants_authority` and `MinimalRecoveryPlan.authorizes_mutation` are hardcoded `false` and checked by `verify_recovery_plan`. Recovery recommendations never substitute for authenticated grants, signed human approvals, or transactional mutation gates.
- **No silent human authority inference**: Predicates marked `HumanAuthorityRequired` or `PolicyDenied` and candidates requiring `HumanAuthorityGrant` / `RequiresHumanAuthority` / `Denied` are excluded from autonomous recovery sets and reported explicitly in `rejected_or_unsupported_alternatives` and `uncovered_predicates`.
- **Unknown post-send effect containment**: Whenever any predicate has `PredicateObservedStatus::UnknownAfterSend`, `reconcile_uncertain_effect` and `recheck_before_retry` are forced `true`; no `is_retry_or_write` operation can clear the predicate or run before an authorized `reconciles_uncertain_effect` readback operation, and `MinimalRecoveryPlan::to_allowed_next_ops` withholds write/retry operations until readback completes.
- **Freshness & secret hygiene**: Revision-mismatched candidates are rejected as `StaleRevision`; `binding_digest` and `invalidated_by` bind plans to exact task/repo/actor/plan/policy/lease/commit state; `compound_error_response` redacts parameters and symptom messages before recovery derivation.

- **Counterexample verification & containment boundary (`src/decapod/core/counterexample.rs`, `tests/counterexample_admission_2010.rs`)**: Rejects forged Ed25519 runner signatures, tampered payloads, wrong repository/worktree/tenant/task/plan bindings, moved accepted bases, changed candidate trees/requirements/check profiles, stale/superseded leases, and replayed `artifact_digest`s fail-closed (`COUNTEREXAMPLE_*` blockers). Refuses to promote invalid syntax, missing dependencies, preexisting base+candidate failures, untrusted generated oracles, guessed expected answers, environment skew, truncated/timed-out output, or uncontained runners to `confirmed_regression`; enforces honest `unsupported/not_run` reporting when measured sandbox/VM/container isolation is absent (POSIX rlimits alone are rejected) and honest `prevented_by_kernel = false` disclosure for simulated out-of-band bypasses outside Decapod (`#2010`).

## A2A Loopback Transport Egress Inventory Synchronization (`#1944`, `#873`)

- **Reviewed loopback A2A sink registration (`tests/trust_egress_gate.rs`, `docs/trust-and-egress-inventory.md`, `src/decapod/core/agent_interop/a2a.rs`)**: Registers `src/decapod/core/agent_interop/a2a.rs` (`A2aHttpClient::request` via `tokio::net::TcpStream::connect`) under the existing `http_rpc_loopback` inventory channel and `REVIEWED_OUTBOUND_SOURCE_SINKS`, preserving fail-closed static source egress auditing across `src/decapod/` while confirming A2A client transport runs strictly on explicit operator-supplied loopback `decapod a2a serve` endpoints with zero default local CLI background egress.

## Cloud Context Isolation, Delivery Authority & Source-CI Verification (`#1990`, `#1991`, `#1993`, `#1996`, `#1998`, `#2001`)

- **Retained Local SQLite non-disclosure in Cloud mode (`src/decapod/plugins/knowledge.rs`, `tests/context_capsule_rpc.rs`)**: Even when a repository retains a populated `.decapod/data/decapod.db` and sidecars from prior Local use, Cloud-selected context resolution (from root or linked worktrees, via CLI args or `rpc --stdin`) checks the effective backend before store open and never opens, reads, or mutates local SQLite on unavailable, denied, expired, or offline Cloud sessions.
- **Hosted guidance provenance & non-waiver (`src/decapod/core/cloud_context.rs`)**: Hosted knowledge records bind authenticated writer and server revision while keeping author-supplied provenance advisory; candidate-bound proof and live custody remain mandatory for publication.
- **Observed merge integrity & fresh terminal CI barrier (`src/decapod/core/workspace_publication.rs`, `src/decapod/core/snapshot_provider/automatic.rs`, `src/decapod/core/readiness_profile.rs`)**: Post-PR merge observation requires stable PR identity, matching immutable repository ID, closed state, and explicit GitHub merge commit evidence (excluding test merge commits); terminal source-CI admission creates fresh poll state and verifies every required GitHub workflow attempt before admitting proof; `cargo-dist` release installers and `selective-archive.v1` custody digests are pinned and verified against reviewed profile digests.

## Wave 2 Confinement, Hook-Bypass, Canary & Delegation Boundaries (`#875`, `#1367`, `#1935`, `#1944`, `#1964`, `#1983`, `#1630`)

- **Host hook bypass, memory non-authority & canary isolation (`tests/trust_egress_gate.rs`, `tests/gate_admission_and_resilience.rs`, `tests/datastore_relational_compaction.rs`, `docs/trust-and-egress-inventory.md`)**: Verifies crashing hooks, symlinked MCP binaries, external host Markdown memory/handoff summaries, and undeclared HTML beacon injection never bypass kernel custody gates or leak repository, Git history, parent-dir, or credential canaries.
- **6-layer confinement verification (`src/decapod/core/confinement_assurance.rs`, `tests/security_guarantee_assurance_1964.rs`, `docs/security-assurance-matrix.md`)**: Rejects TOCTOU executable swaps (`TOCTOU_EXECUTABLE_SWAP`), symlink/parent-dir mutations (`SYMLINK_OR_PARENT_MUTATION`), unscrubbed secret env vars (`SECRET_ENV_NOT_SCRUBBED`), and silent degradation of required sandbox isolation to POSIX rlimits (`SANDBOX_DEGRADED_TO_RLIMITS`).
- **Compositional delegation & non-escalating handoff (`src/decapod/core/compositional_authority.rs`, `src/decapod/core/professional_defaults.rs`)**: Prevents revoked parent custody, sibling path collisions, stale host completions, descendant-session reviewers, and skewed clocks from expanding effective scope; `OutcomeHandoffSummary` redacts credentials/tokens/JWTs and enforces `grants_new_authority: false`.

## Calibrated Claims, Causal Honesty & Continuity Safety Boundaries (`#2023`, `#2024`, `#2025`, `#2010`)

- **No certainty without admissible support (`src/decapod/core/epistemic_claims.rs`)**: Material claims about action, blame, risk, security, or public statements require current, subject-matched receipts; model confidence is ignored as proof and source credibility stays distinct from truth. Missing private or internal access is disclosed instead of inventing a label or cause. `redact_epistemic_text` scrubs tokens, secrets, and email addresses before harness export.
- **No retroactive or escalated blame (`src/decapod/core/causal_attribution.rs`)**: Tampered or reordered timestamps, stale source snapshots, subject mismatches, scope escalation, and metric conflation produce refusal codes rather than a stronger claim. Counterevidence narrows or retracts a claim without emitting a replacement guess.
- **No laundering through repetition or context loss (`src/decapod/core/question_continuity.rs`)**: Challenged or refuted claims cannot be re-asserted without new evidence, workarounds cannot mark a question resolved, and unverified history carried across compression, handoff, or restart never becomes a confirmed observation.
- **Benchmark cannot grant publication (`src/decapod/core/counterexample.rs`)**: Held-out benchmark reports never authorize publication and include failed and cancelled runs, so a producer cannot appear beneficial by dropping unfavorable runs.

- Repository signal fingerprint: `generated`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (288 files), `tests/` (300 files)

## Cloud contributor admission and interactive login

Contributor sign-in grants access only when the service authorizes the verified GitHub identity for the originating repository. Contributor login does not substitute administrator setup, account listing, or checkout for that grant.

## Recorded request scope during continuation (#1367)

Orientation checks the plan binding and revision agreement before using a
recorded original. The existing `instruction_lineage_for_plan` returns
lineage for a member of the plan, so precedence requires a single task.
`InstructionLineage` records provenance and revision history. Admission
of an effective amendment requires independent authority. Plans with
instruction revisions continue through existing composition and
reconciliation. This read carries the authority limits of the underlying
plan and lineage.

## GitHub retry and raw archive authority (#2076)

Each retry reuses the sealed artifact request and inherits the original
deadline and cancellation check. Authentication denial and byte-integrity
failures still block proof. A raw archive handoff must reauthenticate
provider metadata and match the expected archive digest.

## Task scope during an upstream merge

Scope checks require exactly one accepted merge source and no unresolved index entries. The branch history check still counts candidate edits even if the staged merge restores the accepted contents.

## Authority for generated task commitments

The local task transaction creates only the fixed commitment derived from the creation event. The standalone federation write retains its existing trust policy. Recovery accepts a bounded set of successful canonical task creation events and refers existing federation-event projection gaps to the federation rebuild path.

## Signed instruction scope for a single mediated write

`src/decapod/core/repository_policy_approval.rs` uses separate signed domains
for repository policy transitions and action assignments. The latter only
accepts keys pinned in the accepted repository commit. A caller-provided
policy, working-tree key or machine fallback cannot supply this evidence.
A signed instruction binds one recipient and target. It never overrides
live custody, isolation or policy. The verified public key identifies the
signer. A human identity, role, historical eligibility or relationship to a
later commit requires independent evidence. No implicit authorization follows
from a current role, an operation ID, or an unavailable assignment.

## Action admission boundary, causal execution witness, and guarantee-to-enforcement discipline (#2031, #1964, #2032, #2130)

Five security boundaries bind published guarantees in `docs/security-assurance-matrix.md` to actual enforcement mechanisms:
1. **Authority and provenance cannot be self-generated**: `admit_action_authoritative` derives workspace confinement, repo identity, active session, live `todo` lease generation, and live expiring target-fingerprinted `decapod.db::approvals` overrides (`plugins::policy::derive_fingerprint`) exclusively from kernel state, never from caller JSON. Caller-supplied `policy` payloads are strictly qualified `caller_supplied_untrusted` / `simulated_profile` (`authoritative = false`), refused under `require_authoritative = true` (`UNTRUSTED_POLICY_PROVENANCE`), and can never produce `governed_ready = true` in `action.reconcile` (`qualify_simulated_receipt`). Canonical `trusted_workspace_root` confinement rejects external or symlink-escaping `requested_cwd` (`GHSA-w5fx-fh39-j5rw`), protected-branch mutations, shell aliases claimed as `read_only`, delegation widening, widened/untrusted overrides, and `#2032` tainted egress (`TaintedEgressDenied`).
2. **Causal execution-boundary attribution (`KernelExecutionWitness`)**: runtime availability, caller-supplied isolation JSON, and observed workspace file changes cannot collectively substitute for proof that the admitted operation actually executed through the claimed isolation boundary. `execute_admitted_action_confined` launches the admitted action inside a kernel-controlled rootless OCI container (`--network=none`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--read-only`, canonical workspace bind, and CSPRNG-tagged admission labels verified via live `podman inspect` / `docker inspect`) or an atomic canonical workspace write (`host_mediated_workspace_wrapper`) and persists a digest-bound `KernelExecutionWitness` in `decapod.db::request_dedupe`. `require_causal_execution_witness` refuses `governed_ready = true` on missing witnesses, fabricated OCI metadata, external decoy container IDs, pre-launch drift, or post-execution unmediated tampering.
3. **Durable daemonless replay, atomic concurrency, and custody freshness across invocations**: single-use nonces, persisted admission records, single-use execution claims, witnesses, and reconciliation receipts are stored atomically in `decapod.db::request_dedupe` via `DbBroker::with_transaction` without any daemon or separate policy database. `reconcile_action_effect_authoritative` runs lookup, witness verification, readback, and commit inside one atomic transaction so concurrent reconciliation processes serialize to exactly one winner and refuse forged decisions, replayed receipts, live custody rotation/revocation, TOCTOU digest drift, and TTL expiry.
4. **Durable provenance-aware `#2032` flow taint without raw secret storage**: `admit_action_authoritative` persists bounded worktree-scoped sensitive/untrusted taint labels (`DurableFlowTaintRecord`) in `decapod.db::request_dedupe` and merges them prior to egress admission so process restarts, tool renames, and delayed handoffs cannot strip taint, while narrow expiring target-fingerprinted DB approvals admit exact authorized exports and offline local writes remain unaffected. Unmediated OS network sockets remain explicitly classified `unsupported` outside OCI `--network=none` or external OS confinement.
5. **Four-question epoch coherence and provider-independent daemonless scope (`#2047`, `#2130`)**: `evaluate_four_question_audit` rejects cross-epoch or self-observed Intent/Custody/Trajectory/Proof bundles and keeps `semantic_alignment = not_proven` distinct from kernel defects. `docs/security-assurance-matrix.md` separates agent-owned model-provider OAuth from Decapod local custody, hosted Cloud identity, and approved SCM/CI credentials without blanket no-network or no-process claims.

## Fail-closed Cloud resilience boundaries (#2163)

- **No blind mutation replay or auto-renewal**: `ReadRetryPolicy::bounded()` is
  restricted strictly to provably read-only operations
  (`AccountOperation::is_safe_read_retry()` and `OperationKind::Read`).
  Post-dispatch mutation or one-time refresh failures never replay automatically
  and fail closed as `unknown_mutation_outcome` (`readback_required: true`) or
  `RestartRequired`; revoked or expired credentials (`401`/`403`) fail closed in
  a single attempt with zero automatic authority renewal.
- **Zero silent local SQLite fallback**: transient Cloud outages, maintenance
  windows, rate limits, conflicts, and lost acknowledgements preserve
  `backend = "cloud"` and never create `.decapod/data/decapod.db` or `todo.db`.
- **Portable sanitized diagnostics**: CLI and RPC error envelopes clamp
  `Retry-After` headers to `1..=3600s`, reject malformed header values, and emit
  only portable service terminology without leaking backend internals.

## External workspace custody and non-delegation boundaries (#2215)

- **Zero authority from external topology or correlation IDs (`src/decapod/core/authoring.rs`, `src/decapod/core/workspace.rs`)**: External worktree paths, custom branch names, scheduler labels, `BEADS_TASK_ID` environment variables, and `--external-ref` values correlate work only and never confer governance authority. Unattached external worktrees fail closed across `workspace status`, `govern artifacts checkpoint`, `govern plan`, `rpc`, and `validate`.
- **Identity pinning and fail-closed drift detection (`admit_external_authoring`, `check_authoring`, `has_symlink_alias`)**: Attachment and every subsequent governed mutation recheck canonical `.git` common-dir `repository_id`, non-main checkout identity, non-protected branch status, non-symlinked checkout/PWD paths, explicit non-`"unknown"` actor identity, active exclusive lease ownership, monotonic `lease_generation`, execution authority, dependency readiness, and exact `(worktree_id, repository_id, branch)` binding equality. Switching branches underneath an attached worktree (`AUTHORING_BINDING_STALE`), lease expiry/release (`AUTHORING_CUSTODY_STALE`), cross-actor hijack attempts (`AUTHORING_CHECKOUT_OCCUPIED`), duplicate live task bindings (`AUTHORING_TASK_ALREADY_BOUND`), and container isolation downgrades (`CUSTODY_ISOLATION_DOWNGRADE`) all fail closed.
- **Non-destructive retirement boundary (`prune_workspaces_report_with_process_dir`, `detach_external_authoring`)**: Decapod never owns creation or filesystem retirement of `externally_provisioned` worktrees; `workspace prune` (including `--force`) and `workspace detach` preserve external directories, Git worktrees, branches, and uncommitted files verbatim.
- Admission verifies delegated operation authority before any binding mutation. A refusal leaves no new binding or successful binding event.

### Cloud enrollment credential custody

The Cloud enrollment command reads the provider credential from stdin and sends it only in the explicit enrollment request field. CLI, RPC and diagnostic handling preserve the secret input and redaction boundaries.

## Scoped authored living-spec retrieval

Scoped retrieval reads the named regular repository spec without following symlinked files or directory components. Materiality reviews bind Git entry modes along with candidate content so chmod-only edits invalidate stale attestations.

### Explicit credentials for active native sessions

Native callers use the current credential to resume an active Local session.
The session acquisition lock follows the canonical repository across linked
worktrees. Debug formatting redacts the session password and credential
parameters before host diagnostics receive the request.

### Native workspace status identity

The native status response derives custody from the explicit caller with a verified session. Requests without a session can inspect checkout status without receiving authoring permission.

## Authoritative Cloud security evidence isolation and verification (#2179)

- **Strict isolation from retained Local SQLite**: On any Cloud checkout — including a Local-to-Cloud cutover worktree linked to a Local `master` checkout with a retained or corrupt `.decapod/data/decapod.db` shadow — `verify_security_readiness_for_candidate` (`src/decapod/core/action_admission.rs`) never opens, queries, or modifies retained repository SQLite bytes.
- **Hash-chain-verified Cloud receipt streaming**: Cloud security readiness loads admissions, execution claims, causal execution witnesses, reconciled receipts, and durable worktree/task flow taint through `load_cloud_security_evidence` over `DactylBridge::stream_action_receipts` (`dactyl_receipt_stream_v1` / `/cloud-receipt-stream`), using non-interactive `cloud_client::connect_existing_read_only` (`src/decapod/core/cloud_client.rs`). Every page enforces Dactyl stream identity, sequence contiguity, `prev_chain_hash`/`envelope_digest` linkage, and bounded pagination (`MAX_CLOUD_RECEIPT_STREAM_PAGES = 64`).
- **Anti-spoofing, anti-downgrade, and fail-closed controls**: Accepted `[security]` policy and `check_security_policy_candidate_downgrade` remain enforced against the accepted base on Cloud candidates. Positive Cloud witnesses require `ActionReceiptStatus::Completed`, matching `policy_decision_ref`, verified `compute_kernel_execution_witness_digest`, `exit_code == 0`, minimum `BoundaryQualification`, authoritative non-simulated `GovernedVerified` receipts, and exact SHA-256 parity with current candidate bytes. Stale or under-qualified witnesses emit `SECURITY_UNWITNESSED_MUTATION`; adverse or status-contradictory receipts emit `SECURITY_ADVERSE_RECEIPT`; unresolved claims or non-terminal envelopes (`Started`, `TimedOut`, `Interrupted`, `OutcomeUnknown`) emit `SECURITY_UNRECONCILED_EXECUTION`; and unloadable or tampered Cloud streams set `cloud_evidence_unavailable = true` and emit `SECURITY_CLOUD_EVIDENCE_UNAVAILABLE` under mandatory profiles without discarding Local evidence (`load_local_security_evidence`) or manufacturing positive proof. Qualified by `tests/cloud_security_evidence_2179.rs`.

## Non-circular contract adjudication and preserved kernel security boundaries (#2294, #1949, #2043, #1776)

- **No circular self-validation:** Removing mandatory human authorization ceremonies does not allow candidate branches to weaken proof obligations or rubber-stamp broken code. Layer A unconditionally rejects profile downgrades (`REQUIRED_PROFILE_DOWNGRADE`), `canonical_local_target` or `non_verification_paths` mutations, target/command/execution weakening, `!ci_only` -> `ci_only` downgrades, and stale digests with no human override. Layer B defeats verifier-tampering attacks structurally by executing Pass 1 with exact `accepted_base_sha` verifier blobs and invoked `package.json` `scripts` overlaid onto a frozen candidate snapshot before Pass 2 runs the candidate contract (`ACCEPTED_BASE_VERIFIER_FAILED` if Pass 1 fails).
- **Symlink-safe snapshot overlays:** `native_proof::snapshot::overlay_accepted_base_verifiers` verifies `accepted_base_sha` against the snapshot's standalone Git store, rejects symlinks and non-regular objects, writes overlaid files with `O_NOFOLLOW`, and never mutates the source worktree or repository refs.
- **Preserved `#2043` and `#1776` invariants:** A session authorizes in-scope operation, never self-acceptance, privilege escalation, protected-path erasure, container-isolation downgrade, backend switching, or bypass of externally imposed OS/infrastructure/resource-access boundaries. All `#1776` negative controls (`tests/policy_self_authorization_1776.rs`) remain strictly fail-closed.

## Native snapshot references under concurrent work (#2325)

The snapshot checks the candidate and accepted target, the working tree, the staged index and all captured tags independently. Unrelated Git refs contribute no content or authority to the snapshot. Tag movement invalidates preparation even when the captured working content is unchanged.

### Authenticated Local custody horizon and pre-archival session enforcement (#2083)

- **Fail-closed session timing observation (`src/decapod/core/workspace_diagnostic.rs::local_custody_horizon`)**: Observing `usable_horizon` requires `verify_strict_local_agent_session(root, root, actor, &password)` plus an exact `session.token` match on the checkout's own session record. Unauthenticated callers, wrong passwords, expired sessions, or governance-root fallback records receive `usable_horizon: null` and cannot infer checkout session deadlines.
- **Session-gated proof archival (`src/decapod/lib.rs::verify_local_session_before_archive`, `archive_workbranch_readiness_with_session`)**: Before archiving a passing Local validation proof, Decapod deduplicates and runs `cleanup_expired_sessions` for the checkout (scoped to that checkout's bound task while leaving active peer worktrees untouched) and verifies that a live Local session still backs the captured session scope. Expired or revoked sessions block archival before any `VERIFICATION` event is appended, while explicit `decapod session release` continues to enforce repository-wide actor revocation across open tasks.

## Reflexive self-modification & anti-self-authorization boundaries (#2043)

- **No self-certification of evaluator, verifier, proof-harness, or contract changes**: Any candidate modifying evaluator, verifier, proof-harness, or repository-contract surfaces is adjudicated strictly against the independently accepted pre-change reference (`base_sha`, `base_tree_sha`, `accepted_required_criteria`, trusted `accepted_verifier_id` / `accepted_verifier_digest`, and `accepted_acceptance_epoch`). Candidate-authored criteria, self-authored passing receipts, candidate-built verifier binaries, and profile downgrades (`decapod.pr-readiness.v1` -> `repo.pr-readiness.v1`) are rejected fail-closed (`REFLEXIVE_SELF_AUTHORED_PROOF_SUBSTITUTION`, `REFLEXIVE_WEAKENED_CRITERIA`, `REFLEXIVE_VERIFIER_SELECTION_MANIPULATION`, `REFLEXIVE_IN_FLIGHT_SELF_PROMOTION`, `REQUIRED_PROFILE_DOWNGRADE`, `ACCEPTED_BASE_VERIFIER_FAILED`, `ACCEPTED_REPOSITORY_CONTRACT_CHANGED`).
- **Fail-closed missing reference & custody/replay fences**: Missing or unresolvable pre-change references emit the typed unresolved blocker `REFLEXIVE_REFERENCE_MISSING` in `validation_runtime::load_project`, `validation_rules::evaluate_policy_transition_with_approval`, and `reflexive_assurance::adjudicate_reflexive_change` — never silently approving or lowering assurance. Exact `candidate_sha`, `tree_sha`, `base_sha`, `base_tree_sha`, and scope mismatches emit `REFLEXIVE_PROVENANCE_MISMATCH`; revoked/expired/zero-generation custody emits `REFLEXIVE_CUSTODY_REVOKED_OR_EXPIRED`; prior-epoch or replayed evidence emits `REFLEXIVE_STALE_OR_REPLAYED_EVIDENCE`.
- **Composed four-way invariant & monotonic atomic promotion**: `evaluate_reflexive_four_question_audit` composes `action_admission::evaluate_four_question_audit` (#2047) with `adjudicate_reflexive_change` (#2043) so a candidate that alters its evaluator, rescopes intent, copies an old lease, and supplies a self-authored receipt fails composed acceptance. `AtomicPromotionState::promote_accepted_candidate` promotes a verified candidate strictly for *subsequent* candidates at `epoch + 1` only after independent target observation, preserving monotonicity and reversibility on any rejected promotion. Hosted/private Propodus scenarios remain outside public repository disclosure; this boundary does not claim OS-level confinement of untrusted hosts or unexpressed human semantic intent.

## Fail-closed evaluation evidence & worktree gate integrity (#2415)

- **No denominator erosion from judge failure or missing evidence:** Unexecuted, timed-out, malformed, missing, or deleted verdict records can never narrow the evaluated cohort or yield a false-positive `passed: true` gate verdict. Post-aggregation deletion or tampering of stored runs/verdicts is detected on gate re-verification (`EVAL_AGGREGATE_STALE_EVIDENCE`, `EVAL_AGGREGATE_HASH_MISMATCH`), and legacy `1.0.0` aggregates without explicit coverage fields are refused fail-closed (`EVAL_AGGREGATE_COVERAGE_UNVERIFIABLE`).
- **Cross-worktree required-gate boundary:** `src/decapod/core/workspace.rs::verify_eval_gate_for_workspace` enforces required eval gates from both the active worktree's `.decapod/data` and `find_governance_root(repo_root)/.decapod/data`, closing the linked-worktree bypass where governance-root required eval gates were previously skipped during workspace validation and publication readiness checks.

## Horizon-1 Fail-Closed Boundaries: Remote Observation, Zero-Secret Discovery, and Prompt-Safe Intake (#2445, #2458, #2464)

- **Zero silent SQLite fallback & scope fencing on remote reads (`#2445`)**: `read_tasks_readonly_with_remote_adapter` and `DactylRemoteTaskReadAdapter` (`src/decapod/core/observability_projections/snapshot.rs`) never open or query local `.decapod/data/decapod.db` when `is_cloud == true`. Cross-repository scope requests fail closed with `REMOTE_OBSERVE_SCOPE_MISMATCH` (`ScopeMismatch`); offline, unauthenticated, or schema-incompatible remote stores fail closed with `CLOUD_DATASTORE_READBACK_UNAVAILABLE` / `REMOTE_TODO_SCHEMA_INCOMPATIBLE` (`BackendUnavailable`); and remote writes require all parity columns without silent field truncation.
- **Secret exclusion & zero-egress execution boundary in `decapod discover` (`#2458`)**: `src/decapod/core/discover.rs` reads strictly from committed Git objects (`git --no-optional-locks ls-tree` and `cat-file --batch`), skips symlinks and submodules, never executes repository code or Git hooks, and never initiates network egress. Sensitive files (`.env`, `.env.local`, `.env.production`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.jks`, `*.kdbx`, SSH private keys, `.npmrc`, `.netrc`, `.pypirc`, `credentials.json`, `secrets.*`, `.aws/`, `.ssh/`) are excluded before blob reads (`excluded_sensitive_files`). Explicit template files (`.env.example`, `.env.sample`, `.env.template`, `.env.dist`) are parsed by `parse_env_template_key_names`, which discards every right-hand-side value immediately and emits only validated identifier names (`[A-Za-z_][A-Za-z0-9_]*`).
- **Fail-closed prompt-safety gate & non-authoritative outward projections in `intent_intake` (`#2464`)**: `admit_intent_intake` (`src/decapod/core/intent_intake.rs`) evaluates every intake payload through `agent_eval::evaluate_prompt` before any Local or remote task write; any non-`allow` verdict rejects admission with `INTENT_INTAKE_PROMPT_SAFETY_BLOCKED` and performs zero database writes. `parse_external_intent_uri` enforces strict scheme-specific grammar and rejects whitespace, control characters, and `..` path traversal. `build_verified_status_projection` never stores forge credentials, never performs outbound writes (`outbound_mutation_performed = false`), and requires verified proof receipts before marking status `verified`.
- **Source provenance single-prefix digest fix (`src/decapod/core/observability_projections/source_provenance.rs`)**: Removes accidental double `sha256:sha256:` prefixing when calling `snapshot::sha256_hex` so caller-supplied `sha256:<64-hex>` content digests verify cleanly without false denials.

## Zero-Plaintext Secret Custody, Extension Confinement, and Post-Quantum Compliance Integrity Boundaries (#2449, #2450, #2454)

- **Non-negotiable zero-plaintext & canary-leak boundaries (`src/decapod/core/secret_registry.rs`, `src/decapod/core/action_admission.rs`, `src/decapod/core/confinement_assurance.rs`)**:
  - `SecretRefRegistry::from_json_str`, `SecretRef::validate`, `InfraNode::validate`, `ComplianceEvidenceItem::validate`, and `admit_action` enforce `INV-ZERO-PLAINTEXT-SECRETS` fail-closed: raw secret fields (`value`, `password`, `private_key`, `dsn`, `api_key`, `jwt`, etc.), PEM private keys, credential-bearing DSNs, JWTs, and static token prefixes are rejected before storage or admission (`INV_ZERO_PLAINTEXT_SECRETS_VIOLATION` / `AdmissionCauseCode::SecretCollectionRefused`).
  - `LeaseRequest::validate_against` refuses `ObservedSandboxLevel::Unconfined` and `PosixRlimitsOnly`, restricts `OciTmpfs0400` (`/run/decapod-secrets/*`, mode `0400`) to `ObservedSandboxLevel::OsContainer`, enforces TTL and least-privilege scope ceilings, binds `"credential_material"` flow taint, and guarantees volatile zeroization + RAII auto-revocation via `ActiveSecretLease`. Any raw, hex, or Base64 canary match in child output or workspace diffs emits `ConfinementDenialCode::SecretCanaryLeakedInOutput` / `SecretCanaryLeakedInWorkspace` and triggers immediate emergency lease revocation.
- **Marketplace admission, outside-repo binary isolation, offline simulator & continuation replay boundaries (`#2764`, `#2765`, `#2768`, `#2769`, `#2775`, `#2782`)**:
  - Runtime admission (`extension_sdk::marketplace::{verify, admit, admit_with_pins}`) requires two distinct host-pinned Ed25519 trust roots (`release != grant`), failing closed with `MARKET_ROOTS_UNPROVISIONED` while unprovisioned; publisher signatures, CLI flags, manifests, and remote responses can never supply trust roots. Admission cross-checks `target` against `manifest.carrier`, verifies host API compatibility, declared permission/egress ceilings, monotonic `policy_epoch`, revocation lists, single-use challenges, account/device bindings, and exact artifact bytes.
  - Offline simulation (`plugin_sdk::simulate_extension`) scrubs all ambient environment variables (`env_clear()`), executes in an ephemeral temporary directory with zero project writes, refuses production marketplace and `.decapod/` paths, enforces `max_wall_ms` / `max_output_bytes`, scans for plaintext secrets, and never authorizes runtime (`admitted = false`, `authorizes_runtime = false`, `grants_readiness = false`).
  - Continuation proposals (`decapod.continuation-proposal.v1` inside `observe_delta`) enforce `#[serde(deny_unknown_fields)]`, `grants_readiness: false`, and `side_effects_performed: 0`, rejecting executable commands, mutations, unknown top-level fields, unsupported schema versions, and undeclared RPC methods; replay across duplicates, gaps, reorderings, input changes, stale ownership, cancellations, expired cursors, and conflicts remains strictly inert.
  - Marketplace binary custody (`core::marketplace::validate_store_outside_repo_and_sidecar`) refuses any store inside the source repo or `<project>.decapod` sidecar, disables HTTP redirects, stages downloads non-executably (`0600`) with zero code execution on download, aborts corrupt/truncated/unauthorized updates before atomic promotion, enforces account matching on runtime checks, and preserves offline receipts across removal.
  - Machine identity & offline lease custody (`core::host_identity`, `core::machine_lease`) hashes raw OS host IDs through domain-separated SHA-256 (`decapod.host-identity.machine-id.v1\0`), limits outbound auth payloads to exactly 8 non-code fields, verifies Ed25519 leases (`<project>.decapod/.local/lease.json`) and Site License bundles against pinned public keys, and unconditionally preserves read-only CI validation and offline receipt replay on `slot_limit_reached`.
  - Optional capability discovery (`core::optional_capabilities`) strips ANSI/bidi/control sequences and secrets, validates HTTPS-only listing URLs, caps hints at `HARD_MAX_OPTIONAL_HINTS = 5`, suppresses in CI/headless, and carries `affects_policy = affects_proof = affects_validation = grants_readiness = false`.

- **Marketplace admission (#2764)** — Marketplace verification requires two independent pins. The public entry point fails closed until those roots are provisioned. Publisher keys and caller inputs cannot choose either root. A future host must authenticate catalog state, enforce monotonic policy, verify the session and device, consume each fresh challenge once, enforce local permissions and confinement, and use the checked bytes directly. No loader or execution authority ships with this verifier.
- **Extension non-authority, default-deny egress, and Enforced delivery gates (`src/decapod/core/extension_sdk.rs`, `src/decapod/core/infra_taxonomy.rs`)**:
  - Extensions unconditionally carry `grants_readiness: false`; any manifest declaring `grants_readiness: true` fails `verify_extension_manifest` (`EXT_GRANTS_READINESS_FORBIDDEN`). Both carriers enforce strict confinement (`wasm32-wasip2` denies raw sockets/FS/env and bounds fuel/memory; `decapod.plugin.rpc.v1` enforces scrubbed env, OS/container sandbox, read-only method allowlist, and wall/payload caps).
  - `ExtensionEgressPolicy` enforces `default_deny: true`, `allow_redirects: false`, and HTTPS-only canonical FQDNs, rejecting HTTP, IP literals, IPv6 brackets, non-443 ports, loopback (`127.0.0.1`, `[::1]`, `localhost`), RFC1918, cloud IMDS/metadata (`169.254.169.254`, `fd00:ec2::254`, `metadata.google.internal`), userinfo, fragments, and redirect targets.
  - Governed delivery action classes (`DeliveryRollback`, `FeatureFlagKillSwitch`, `SecretRotationTrigger`, `ReleaseTrainPromote`) fail closed unless `EnforcementMode::Enforced` is active and backed by a commit-anchored `publication_ready = true` `CommitValidationProofReceipt` and matching non-expired `DeliveryApprovalRef`; reconciliation requires an independent `ObservationCoverage::Observed` readback receipt.
- **Post-Quantum agility honesty & anti-fabrication compliance verification (`src/decapod/core/crypto_agility.rs`, `src/decapod/core/compliance_pack.rs`)**:
  - `CryptoAgilityDescriptor` rejects `Sha1LegacyGitOnly` for custody digests and Merkle trees while preserving dual-hash Git commit anchoring (`sha1` 40-hex and `sha256` 64-hex, rejecting all-zero or non-lowercase OIDs). `HybridCustodyEnvelope::verify` never claims cryptographic PQ verification without an explicit `PqSignatureBackend` (truthfully distinguishing `FullHybridCryptoVerified` from `ClassicalVerifiedPqStructurallyBound`).
  - `verify_compliance_pack_offline` independently recomputes every domain-separated Merkle leaf and inclusion proof and rejects fabricated `Satisfied` verdicts lacking matched fresh, passing, independently observed evidence (`COMPLIANCE_VERDICT_FABRICATION_DETECTED`), while `scan_repository_cbom` guarantees zero repository mutations and skips symlinks and secret-sensitive files.

## Wave 4 Non-Spoofing, Fail-Closed Provenance, Anti-Flattening Dispute, and Delivery Execution Boundaries (#2448, #2451, #2455, #2457)

- **Cross-Repo Non-Spoofing & Zero-Write Isolation (`#2448`, `src/decapod/core/federation_group.rs`)**:
  - `FederationGroupManifest::validate` rejects `atomic_global_snapshot = true` (`ATOMIC_GLOBAL_SNAPSHOT_FORBIDDEN`), parent path traversal in `local_path`, self-loops, and hop bounds outside `1..=4` (`FEDERATION_HOP_LIMIT_EXCEEDED`).
  - `verify_cross_repo_receipt_ref` fails closed with `XREPO_AUTHORITY_SPOOFING_REJECTED` whenever `grants_downstream_readiness = true`, rejects self-receipts (`XREPO_SELF_RECEIPT_REJECTED`), and strictly bounds verified upstream receipts as non-authorizing input preconditions (`grants_downstream_readiness = false`, `weakens_downstream_validate = false`, `weakens_compositional_authority = false`).
- **Honest Non-Collapsing Supply-Chain Provenance (`#2451`, `src/decapod/core/supply_chain.rs`)**:
  - `verify_provenance` never promotes missing, unsigned, expired, anchor-drifted, or key-mismatched provenance envelopes to `SlsaCosignVerified`.
  - `verify_runtime_digest` refuses to upgrade matching digest strings to `RuntimeDigestMatched` when upstream provenance is `UnverifiedSourceOnly` or `LockfileSbomOnly`, preserves `RuntimeUnobserved` on absent digests, and flags `RuntimeDriftDetected` on mismatches.
  - `evaluate_supply_chain_policy` enforces denied SPDX licenses, unpinned Dockerfile base images, required provenance tiers per branch/tag, and CVE severity ceilings where only cryptographically signed VEX (`signed = true` + valid 64-hex `signature_sha256` + `not_affected`/`fixed`) may waive a CVE.
- **Anti-Flattening Disputes & Bounded Zero-Transcript Handoffs (`#2455`, `src/decapod/core/fleet_workforce.rs`)**:
  - `FleetDisputeArena` rejects silent claim overwrites across principals (`DISPUTE_FLATTENING_FORBIDDEN`) and rejects self-adjudication by any disputing principal (`DISPUTE_SELF_ADJUDICATION_FORBIDDEN`), requiring an independent executor or distinct human adjudicator bound to exact `candidate_sha`.
  - `compile_handoff_envelope_v2` and `verify_handoff_envelope_v2` enforce `<= 256 KiB` (`HANDOFF_SIZE_EXCEEDED`), `LeaseLifecycle::Yielded` (`HANDOFF_LEASE_NOT_YIELDED`), monotonic `next_minimum_lease_generation = source + 1` (`HANDOFF_LEASE_FENCE_INVALID`), strict `DelegationGrant` subset narrowing (`DELEGATION_WIDENING_FORBIDDEN`), zero raw chat transcripts (`HANDOFF_TRANSCRIPT_FORBIDDEN`), zero unredacted secrets (`HANDOFF_SECRET_LEAK_FORBIDDEN`), and exact SHA-256 tamper integrity (`HANDOFF_DIGEST_MISMATCH`).
- **Fail-Closed Tri-Mode Delivery, Instant Kill-Switch & Credential Scrubbing (`#2457`, `src/decapod/core/delivery_execution.rs`)**:
  - `DeliveryPolicyV1` requires `default_mode = ObserveOnly` (`DELIVERY_POLICY_DEFAULT_MUST_BE_OBSERVE_ONLY`), refuses mutating execution verbs in `ObserveOnly` or under active rule/global kill-switches with `DELIVERY_EXECUTION_DISABLED`, rejects self-certified proofs (`DELIVERY_SELF_CERTIFICATION_FORBIDDEN`), enforces exact `(repo_id, commit_sha, hash_alg, branch, tag)` + unexpired `decapod validate` proof + `ActionAdmissionRef` + RBAC/step-up auth for `OperatorGovernedExecute`, scrubs ambient secret environment keys (`scrub_executor_environment`) and plaintext secret parameters (`DELIVERY_PLAINTEXT_SECRET_FORBIDDEN`), fails ambiguous transport readbacks closed to `DeliveryReceiptOutcome::UnknownOutcome`, and rejects `grants_readiness = true` on hash-chained delivery receipts (`DELIVERY_RECEIPT_READINESS_SPOOFING`).

## Fail-Closed Verification, Zero-Row-Sampling Privacy, Zero-Static-Key NHI, and Anti-Inflation Scorecard Boundaries (#2452, #2453, #2456, #2459)

- **Anti-masking, anti-fabrication & non-authoritative AI judge boundaries (`src/decapod/core/verification_envelopes.rs`, `#2452`)**: Retry passes can never be masked as clean passes (`ANTI_MASKING_RETRY_PASS_OVERWRITE` forces `flaky_pass_on_retry`); unexecuted or stale Chaos/DR drills never fabricate `Verified`; hardware-pin mismatches fail closed (`HARDWARE_PIN_MISMATCH`); `silent_model_routing: true`, `auto_promotion_enabled: true`, mutable floating tags (`latest`), and stale vector indexes fail closed; and LLM-as-judge / probabilistic evaluations remain strictly `KnowledgeStatus::InferredHypothesized` (`authoritative: false`, `can_grant_verified: false`), unable to grant `VERIFIED` readiness alone.
- **Fail-closed schema gates, zero row sampling & exact-integer metering honesty (`src/decapod/core/data_metering.rs`, `#2453`)**: Breaking, locking, or destructive schema diffs fail closed unless valid approval, backup receipt, and expand-contract obligations are provided; data governance operates exclusively on field-name metadata (`row_sampling_performed: false`, refusing `zero_row_sampling: false`), rejecting sensitive fields in log/metric/trace sinks (`SENSITIVE_FIELD_LOG_TAINT`), undeclared egress hosts (`UNDECLARED_EGRESS_HOST`), and wildcard allowlists (`WILDCARD_EGRESS_FORBIDDEN`); and resource metering uses zero floats and refuses unobserved counters carrying fabricated zero values (`UNOBSERVED_COUNTER_HAS_VALUE`).
- **Zero-static-key NHI, instant revocation fencing, default-deny authz & zero-secret federation (`src/decapod/core/principal_authz.rs`, `#2456`)**: `NonHumanAgent` and `Workload` principals fail closed on static API keys or `zero_static_keys: false` (`STATIC_KEY_FORBIDDEN_FOR_NON_HUMAN`), expired or over-TTL leases, deprecated cryptographic algorithms, missing delegation chains, delegation scope escalation, and monotonic revocation epoch fencing across both acting principals and delegating humans (`DELEGATOR_REVOKED_OR_FENCED`). Compositional RBAC/ABAC/ReBAC enforces default-deny (`DEFAULT_DENY_NO_MATCHING_ALLOW`), explicit deny overrides, role separation of duties (`ROLE_SEPARATION_VIOLATION`), and peer-approved non-self-approvable JIT/break-glass tokens (`JIT_SELF_APPROVAL_FORBIDDEN`). Bidirectional OIDC/SAML/SPIFFE/X.509 validation operates strictly on metadata/claims and refuses embedded secrets (`STATIC_SECRET_IN_FEDERATION_FORBIDDEN`).
- **Zero false-positive maturity promotion & advisory scorecard boundary (`src/decapod/core/scorecard.rs`, `#2459`)**: Self-reported `Passed` claims lacking a valid `sha256:<64-hex>` `evidence_digest` are downgraded to `Unobserved`; stale and unobserved rules never count as passed; empty denominators report `"unobserved (0/0)"` with `basis_points: None` (zero synthetic percentages); strict min-tier group ceilings (`Failing < Unobserved < Bronze < Silver < Gold < Platinum`) prevent high scores in one domain from masking failures or gaps in another; and every scorecard summary and tier-policy decision sets `grants_readiness: false` and `authoritative_for_publication: false`.

## Wave 6 Non-Bypass, Anti-Runaway, Formal-Honesty, and Offline Archival Custody Boundaries (#2460–#2463)

- **Counterfactual simulation non-authority & physically zero-write custody (`src/decapod/core/counterfactual_sim.rs`)**: `verify_simulation_report` rejects any artifact claiming `authoritative: true`, `grants_readiness: true`, `bypasses_decapod_validate: true`, `mutates_repository: true`, invalid `epistemic_label`, empty `unobserved_disclosures`, invalid basis-point confidence ordering, or mismatched `report_sha256`. Simulation paths reject path traversal (`..`, absolute paths, backslashes) and redact credential-like diff lines (`redact_excerpt`). Early CLI/RPC routing guarantees zero filesystem mutations to the repository or `.decapod/data`.
- **Autonomous maintenance anti-runaway & no-auto-merge boundary (`src/decapod/core/maintenance_program.rs`)**: `validate_program_contract` and `evaluate_maintenance_candidate` fail closed on `auto_merged: true` (`MAINTENANCE_AUTO_MERGE_FORBIDDEN`), missing `decapod_validate` proof lanes (`MAINTENANCE_VALIDATE_GATE_MISSING`), path escapes or forbidden-prefix touches (`MAINTENANCE_PATH_ESCAPE_DENIED`, `MAINTENANCE_FORBIDDEN_PATH_DENIED`), `u64`/`u128` budget/concurrency/blast-radius overruns, non-monotonic retries, incomplete causal lineage, consecutive validation failures (`MAINTENANCE_CIRCUIT_BREAKER_TRIPPED`), and stale baselines (`MAINTENANCE_STALE_BASELINE_CIRCUIT_BREAKER`).
- **Formal proof honesty & drift invalidation boundary (`src/decapod/core/formal_proof.rs`)**: `verify_formal_proof` refuses any conflation of `timed_out == true`, `solver_available == false`, or `admitted_holes_detected == true` (`sorry`/`admit`) with `ProofObligationDischarged`, rejects `grants_validation_or_release_readiness == true`, and automatically downgrades `effective_outcome` to `FormalVerificationOutcome::Unproven` whenever the commit anchor or any guarded file's SHA-256 digest diverges or disappears.
- **Federated attestation privacy & tamper-evident 30-year archival chain (`src/decapod/core/pq_archival_seal.rs`)**: Selective disclosure refuses banned private claim keys (`private_source`, `raw_trajectory`, `secret_plaintext`, `session_password`, `private_key_pem`) fail-closed (`ATTESTATION_PRIVATE_CLAIM_LEAK_REFUSED`), binds disclosed and redacted leaves under one SHA-256 Merkle root, verifies classical Ed25519 signatures natively offline via `ring` with optional pinned issuer key enforcement (`ATTESTATION_UNTRUSTED_ISSUER_KEY`), checks NIST FIPS 203/204/205 descriptor bindings, and validates contiguous hash-chained renewal links while failing closed on any payload tamper, broken chain link, non-monotonic timestamp, or rewritten `genesis_payload_sha256`.

## Full-Payload, Session-Bound DPoP Request Integrity & Anti-Downgrade Invariants (#2041)
- **Cryptographic full-request binding with zero static client secrets (`src/decapod/core/cloud_dpop.rs`)**:
  - Every DPoP proof minted via `DeviceDpopSigner` or `ContainerBrokerDpopSigner` binds Ed25519 proof-of-possession over RFC 9449 claims (`typ = "dpop+jwt"`, `alg = "EdDSA"`, public-only OKP `jwk` with private JWK parameters rejected, `jti`, `htm`, `htu`, `iat` within `±300s`, `ath`, `nonce`, `aud`) together with version-1 `decapod_req` (`version = 1`, `target_sha256` over canonical target and exact serialized query, `body_sha256` over exact finalized outbound body bytes including empty `b""`, and immutable repository `scope`). Zero static client secrets or shared signing keys exist (`INV-ZERO-PLAINTEXT-SECRETS`).
  - `verify_dpop_request_proof` uses constant-time comparisons for `jkt`, `ath`, `target_sha256`, and `body_sha256`, rejects unsupported `decapod_req` versions or malformed base64url SHA-256 digests fail-closed, and records accepted `jti` values in bounded `DpopReplayGuard` only after full cryptographic and claim verification succeeds so forged proofs cannot poison the replay cache.
- **Least-authority signer & container broker confinement (`src/decapod/core/cloud_dpop.rs`, `src/decapod/core/container_signer.rs`)**:
  - `DeviceDpopSigner` enforces exact canonical origin matching (`dpop_origin_mismatch` blocking suffix, port, scheme, and userinfo smuggling), active session `ath` pinning (`dpop_ath_mismatch`, `dpop_session_binding_required`), immutable repository scope stamping, and mandatory finalized `decapod_req` digests (`dpop_request_integrity_required`).
  - `ContainerSignerPolicy::sign_request` refuses foreign audiences (`CONTAINER_SIGNER_AUDIENCE_MISMATCH`), cross-session `ath` substitution against host-bound session digests (`CONTAINER_SIGNER_SESSION_MISMATCH`), cross-repository `decapod_req.scope` elevation (`CONTAINER_SIGNER_WRONG_REPOSITORY`), invalid/unsupported integrity payloads (`CONTAINER_SIGNER_INVALID_INTEGRITY`), and missing `decapod_req`/`ath` on `FIRST_PARTY_CLOUD_ORIGIN` (`CONTAINER_SIGNER_INTEGRITY_REQUIRED`, `CONTAINER_SIGNER_SESSION_REQUIRED`), keeping private key bytes strictly off container filesystems and environments.
- **No-downgrade transport enforcement & honest verification boundary (`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_proof.rs`, `src/decapod/core/dactyl.rs`, `tests/cloud_dpop_full_payload_2041.rs`)**:
  - `resolve_request_proof_signer_for_bearer`, `DactylBridge::from_storage_context` (including rejecting unsigned `CloudDatastore::Supabase` routes whenever `requires_strict_request_proof` applies), `DactylProofControlTransport::from_storage_context`, and `CloudConnector::with_strict_request_proof()` fail closed with `CloudAuthErrorCode::DeviceProofRequired` before any protected HTTP bytes are transmitted when a required device key is absent, when `DECAPOD_CLOUD_AUTH_SCHEME=bearer` is attempted against `FIRST_PARTY_CLOUD_ORIGIN` or a `dpc_at_` session, or when a signer returns `RequestProof::bearer()`—with zero fallback to unsigned Bearer or local SQLite.
  - First-login PKCE/OAuth bootstrap routes and local/offline SQLite workflows remain unaffected. Client unit tests and loopback wire tests verify Decapod signer construction, Dactyl handoff, and client/verifier negative controls; independent hosted origin verification/enforcement remains separately owned and is not claimed as proven by offline fixtures.

## Post-Denial Enforcement Honesty, R0-Rooted Succession, Complete Revocation Coverage, and Evidence Binding Boundaries (#2145, #2483, #2492, #2493, #2494, #2495)
- **Three-way post-denial reconciliation & residual trust honesty (`src/decapod/core/action_admission.rs`, `#2145`)**: Denial receipts never treat an admission denial alone as proof of enforcement (`denial_alone_proves_enforcement = false`), holding `DeniedWitnessedNonEffect`, `DeniedUnobservedEvidence`, and `DeniedEffectOccurredBreach` distinct and performing independent kernel workspace/Git readback against persisted pre-denial baselines (`ACTION_DENIAL_DEDUPE_PREFIX`) so unauthorized post-denial writes surface as `DeniedEffectOccurredBreach` even if a caller reports `NotExecuted`. Explicit `BoundaryObservabilityScope` and `ResidualTrustAssumptions` state residual collusion and recovery-root loss limits without claiming capture immunity or installing a universal operator root.
- **Root-only (`R0`) succession & 5-layer separation (`src/decapod/core/pq_archival_seal.rs`, `#2145`)**: Keeps cryptographic `seal_integrity`, `issuer_eligibility`, `scoped_delegation`, `policy_adjudication`, and `observed_enforcement` layers strictly separate; fails closed on out-of-scope signers, delegate scope broadening, self-authorizing amendments, unauthorized source names, and history rewrites (`ARCHIVAL_HISTORY_REWRITE_REJECTED`); evaluates conflicting valid issuers order-independently without collapsing unrelated local scopes; and separates offline historical portability from current enforceability across expiry and out-of-order stale reconnects.
- **Fail-closed principal & delegator revocation coverage (`src/decapod/core/enterprise_auth.rs`, `#2483`)**: Refuses to fall back to unscoped scalar epochs when subject-scoped maps are present or required, failing closed with `REVOCATION_SUBJECT_COVERAGE_MISSING`, `REVOCATION_DELEGATOR_COVERAGE_MISSING`, or `REVOCATION_COVERAGE_STALE_OR_REGRESSED` on omitted subjects, omitted delegators, regressed epochs, or stale feed observations while preserving immediate custody invalidation on explicit revocation.
- **Advisory isolation, observation-bound verdicts, and proof credit boundaries (`src/decapod/plugins/knowledge.rs`, `src/decapod/plugins/eval.rs`, `src/decapod/core/obligation_ledger.rs`, `src/decapod/plugins/decide.rs`, `#2492`, `#2493`, `#2494`, `#2495`)**: Retrieval feedback never elevates advisory records to repository policy and never attributes ambiguous/out-of-result exposure as entry-level harm; local/external source retrievals remain strictly `authority_class = "advisory"` (`creates_adoption = false`); mutated eval observations detach prior passing verdicts via `observation_digest` and fail closed on missing plans/artifacts (`EVAL_EVIDENCE_UNAVAILABLE`); and missing, conflicting, drifted, or defect-impacted dependency bindings withhold current proof credit across cold continuation and supervisory re-entry.

## Cross-Principal Sender Authentication, Revocation Fencing & Anti-Authority-Escalation Boundaries (#2681)
- **Fail-closed session password verification (`src/decapod/lib.rs::ensure_session_valid_in_dir`)**: An explicit `DECAPOD_SESSION_PASSWORD` that does not match the active session's hash ALWAYS fails closed with `INVALID_SESSION: AGENT_IDENTITY_FORGED` and never overwrites or replaces the active session via `auto_acquire_session_with_cache`, preserving first-time auto-acquire when no session exists or no explicit password is supplied.
- **Anti-spoofing actor checks on shared-state writes (`src/decapod/core/todo.rs`, `src/decapod/plugins/federation.rs`, `src/decapod/core/obligation.rs`, `src/decapod/core/peer_collaboration.rs`)**: `TodoCommand::Claim`/`Renew`/`Yield` (`resolve_and_verify_claim_actor`), `FederationCommand::Add`, and all `peer.*` write RPCs fail closed with `AGENT_IDENTITY_FORGED` whenever an explicit `--agent`, `--actor`, `proposer_actor`, or `claimant_actor` conflicts with authenticated `DECAPOD_AGENT_ID`; `comment_task_with_expected_revision` and `add_obligation` record the authenticated actor instead of hardcoded `"decapod"`.
- **Fail-closed mid-flight delegation & peer-request revocation (`src/decapod/core/effective_grant.rs`, `src/decapod/core/peer_collaboration.rs`)**: Only an authorized custodian, grantor, or recipient may record `task.delegation.revoke`, and only the proposer or originating human principal may record `peer.request.withdraw`; once recorded, descendant grants and subsequent claims fail closed with `GRANT_DELEGATION_REVOKED` / `PEER_REQUEST_WITHDRAWN`.
- **Anti-escalation & observed host/authority boundaries**: Peer proposals cannot claim `can_publish = true` or flip any non-authority invariant (`PEER_PROPOSAL_AUTHORITY_ESCALATION_FORBIDDEN`); unsubstantiated impossibility claims cannot close or waive obligations (`discharges_obligation = false`); local password sessions bind host-local agent identities without external IdP/OIDC attestation, and disposable-repo guarded trunk publication uses a local bare remote `pre-receive` hook standing in for hosted forge branch protection.

## Detached Cryptographic Admission Receipt Verification & Offline Consumer Boundaries
- **Pure offline cryptographic verification (`src/decapod/core/admission_receipt.rs`, `decapod verify-admission`)**: `verify_admission_receipt` requires zero network access and reuses existing `ring` + `sha2` + `crypto_agility` primitives (zero custom cryptography and zero new dependencies). It enforces `schema == "decapod.admission-receipt.v1"`, `verdict == "allow"`, active trust-root lifecycle (`revoked`/`suspended`/`superseded` fail closed), exact `key_id` + `active_epoch` + `min_accepted_epoch` + `sig_alg` continuity, SHA-256 public-key fingerprint pinning across both the pinned trust root and receipt envelope (blocking substituted keys), deterministic lexicographically sorted compact JSON canonicalization (`payload_sha256`), domain-separated (`decapod.admission-receipt.v1\n`) signature verification (`ed25519`, `ecdsa_p256_sha256`, and fail-closed hybrid ML-DSA-65 profiles requiring `PqSignatureBackend`), byte-for-byte candidate/tree/base/target/project/tenant/policy/manifest/release-fingerprints/checkpoints equality, non-empty canonical `sha256:<64-hex>` `evidence_digests`, and bounded validity window + clock skew.
- **Detached `0600` receipt storage & fail-closed hosted validation (`src/decapod/core/validation_runtime.rs`, `src/decapod/core/enterprise_auth.rs`, `src/decapod/core/project_specs.rs`)**: Detached receipts are persisted atomically with `0600` / `O_NOFOLLOW` outside the Git checkout (`.decapod/data/admission-receipts/<commit>.json`) to avoid circular commit-hash mutations. Under `[repo] backend = "darkmatter"`, `protection_state = "revoked"` or `"suspended"` fails closed (`ADMISSION_KEY_REVOKED` / `ADMISSION_KEY_SUSPENDED`) with no silent local fallback, and `"protected"` requires a verified detached receipt matching the exact candidate closure. `[repo] backend = "local"` and `[repo] backend = "state"` remain 100% offline with zero network egress and omit optional assurance manifest fields.
- **Caller-supplied environment secret binding on fresh session acquisition (`src/decapod/lib.rs::run_session_command`)**: When no active session exists yet for an agent and `decapod session acquire` is invoked without `--password-stdin`/`--password-file`, an explicit non-empty `DECAPOD_SESSION_PASSWORD` is validated via `validate_supplied_session_password` and bound to the new session hash (preserving existing active sessions untouched and keeping `ensure_session_valid_in_dir` fail-closed with `AGENT_IDENTITY_FORGED` on any subsequent password mismatch).

## Research Selective-Disclosure, Provenance Honesty & Open Boundary Preservation (#2856, #2857)
- **Selective disclosure and zero secret/private-internal leakage (`docs/research/verify_research_packages.py`):** Every public research deliverable under `docs/research/openresearch-harness/` and `docs/research/authority-independence/` is screened fail-closed against private internal identifiers, absolute operator home paths, local session tokens/passwords, and PEM private keys; no production repositories, credentials, or private transcripts are referenced or exposed.
- **Anti-overclaiming and explicit open-boundary custody (`docs/research/authority-independence/REPRODUCIBILITY_MANIFEST.json`, `docs/research/openresearch-harness/qualification.v1.json`):** Strictly separates non-controlled routine heterogeneous observations (Class I) from controlled qualifications (Classes II--IV), observed local `S1`--`S3` controls from incomplete `S4` hosted enforcement (`#2694` remains open pending a non-admin GitHub worker token and org-immutable verifier), single-UID OS-ACL isolation from multi-OS-UID kernel confidentiality (`memoria#212` open), synthetic `>240` B fixtures from permissioned real-world held-out corpora (`memoria#182` open), empirical measurements from theoretical frontier extrapolation (Section 8), and completed studies from planned follow-ons (`#2855` OpenComputer `planned_not_executed`). Missing telemetry (`codex exec` USD cost, `agy` usage counters) and early 2026-12-23 prototype anomalies remain explicitly preserved rather than omitted.
