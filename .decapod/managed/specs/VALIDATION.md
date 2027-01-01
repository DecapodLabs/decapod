## Load-Aware Preflight & VirtioFS Git Timeouts (#2901), Canonical Local Target (#2682), HTTP Parity (#2642) & Recovery Docs (#2882, #2871) Verification

- **RED -> GREEN baseline & unit verification (`cargo test --locked --offline --lib`, `62/62` passed)**:
  - **RED baseline** (`rustfmt_timeout_under_load_emits_distinct_fail_closed_code_and_not_drift` on `41fe41061`): failed with `LOCAL_PREFLIGHT_FMT_FAILED` instead of `LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD` (`TIMEOUT_UNDER_LOAD`).
  - **GREEN unit suites**:
    - `core::validation_runtime::local_preflight::tests::*` (`6/6`): bounded timeout clamping (`120s` default, `240s` under load, `[5, 300]s` env clamp, `0`/invalid fallback), fail-closed `LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD` distinct from `LOCAL_PREFLIGHT_FMT_FAILED`, and clean-commit deduplication (1 invocation across identical clean commits, re-run on dirty tree or new commit).
    - `core::entrypoint_integrity::history::tests::*` (`26/26`): bounded `DECAPOD_GIT_CAT_FILE_TIMEOUT_SECS` clamping (`60s` host, `120s` container/load, `[15, 300]s` clamp, `0`/invalid fallback), fail-closed `ENTRYPOINT_COMMIT_DISCIPLINE: TIMEOUT_UNDER_LOAD` on slow `git cat-file`, and negative control confirming genuine hand-edited entrypoint tampering fails without `TIMEOUT_UNDER_LOAD`.
    - `core::workspace::tests::canonical_local_target_resolves_strictly_behind_origin_readonly_and_rejects_drift` & `core::validation_history::integration_tests::canonical_local_target_post_merge_integration_uses_strictly_ahead_origin_readonly_and_rejects_diverged` (`18/18` integration history tests): proves pure-local, synchronized, strictly-behind read-only `origin/<target>` resolution (asserting `refs/heads/main` unchanged for `INV-ROOT-ISOLATION`), post-merge integration acceptance, and fail-closed `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT` on both `diverged` and `local_ahead_of_origin`.
    - `core::validate_slot::tests::*` (`4/4`), `core::docs::tests::*` (`10/10`, including `issue_2762_exact_error_codes_rank_error_recovery_first`), and `core::validation_runtime::snapshot::tests::remote_pre_push_preflight_blocks_missing_claims_and_unformatted_rust_without_push_or_readiness` (`1/1`).
- **Compiled-binary integration verification**:
  - `tests/local_preflight_2848.rs` (`local_preflight_wait_for_slot_serializes_before_cargo_fmt_2901` + `#2848` end-to-end negative controls): proves `decapod validate --wait-for-slot --max-local-slots 1` waits until held slot 0 is released before executing `cargo fmt` once, while still failing closed with `LOCAL_PREFLIGHT_FMT_FAILED` on unformatted Rust.
  - `tests/observability_projections.rs` (`issue_874_bounded_child_timeout_output_limit_and_http_stdio_parity`): verifies 60s outer healthy HTTP-parity timeout (with 65s client read timeout) while preserving fast 150ms timeout and 4096-byte negative controls.
  - `tests/entrypoint_validation_contracts.rs` (`canonical_local_target_cli_readiness_is_source_bound`): verifies canonical local CLI proof, stale base refusal (`STALE_ACCEPTED_BASE`), and revoked local authority (`LOCAL_TARGET_POLICY_UNACCEPTED`).
  - `tests/doc_alignment.rs` (`7/7`) & `tests/docs_manifest_parity.rs` (`1/1`): confirms embedded `docs/agent/error-recovery.md` alignment and public selective-disclosure hygiene.

## Host replacement and merge-order evidence (#2889)

Compare each aggregate against the independent behavior check. Preserve the
original contribution tips before merging and verify the ordered parents of
each result. A fast-forward can otherwise count the same merge twice.
`docs/conformance/ibm-bob-codex-controls-v0.207.md` demonstrates the failure
with split invoice lines. Keep the evaluator outside the candidate tree.
An offline rejection, a client label in `tests/daemonless_lifecycle.rs`, or a
green local suite cannot establish fresh client custody or accepted delivery.
Each live direction needs its own observed claim, check and target readback.

## Public research regression (#2862)

The CI library suite exercises `docs/research/verify_research_packages.py`
and checks mutations for shortened, repeated and misplaced digests, absent
transcript bindings and machine-specific links. The pilot's explicit absence
reasons and the empirical assurance subprocess timings have separate
contracts. Verify the published study with its own checksums and replay.
No public check can independently reconstruct a withheld agent transcript.

## Workflow Rollout Activation (#2642, #2849) & Draft-Gated Release Controller Admission (#2879) Verification

- **RED -> GREEN reproduction (`src/decapod/core/readiness_profile/tests.rs`)**:
  - **RED baseline** on `9256cefe3`: `live_workflows_match_activated_2642_and_2849_digests_and_admit_2879_draft_gated_fixture` failed on `.github/workflows/ci.yml` (`sha256:35d8a88d... != sha256:556fd659...`), `.github/workflows/release.yml` (`sha256:d3de67e9... != sha256:4a573ff0...`), and unadmitted `DRAFT_GATED_RELEASE_WORKFLOW_DIGEST`.
  - **GREEN verification**:
    - `core::readiness_profile::tests` (`52/52` passed): verifies exact live SHA-256 activation of `#2642` and `#2849`, historical `release_pinned_preparation.yml` and `DOCS_DISPATCH_RELEASE_WORKFLOW_DIGEST` digest continuity without weakening assertions, exact `DRAFT_GATED_RELEASE_WORKFLOW_DIGEST` (`sha256:4fc3154c...`) path-bound + paired-`release-images.yml` admission, `.github/release.toml` Step-1 safety invariant, and real bash execution of extracted `host` scripts with a mock `gh` binary across all 5 positive and negative-control scenarios (missing target archive fail-closed, existing-draft upload-before-`--draft=false`, absent-release `--draft`-create-before-`--draft=false`, upload-failure draft retention, and zero-verified-asset `RELEASE_ASSETS_NOT_VERIFIED` fail-closed).
    - `core::init_reconciliation::tests` (`23/23` passed), `tests/source_ci_profile_policy.rs` (`60/60` passed), `tests/release_workflow_policy.rs` (`23/23` passed), `tests/release_cpu_policy.rs` (`6/6` passed), `tests/release_cli_parity_2849.rs` (`3/3` passed against real compiled `decapod`), `tests/doc_alignment.rs` (`7/7` passed), and `tests/docs_manifest_parity.rs` (`1/1` passed).
    - `cargo fmt --all -- --check`, `bash assets/tools/source_ci/pre-build-validate.sh`, and `decapod govern artifacts verify-checkpoints --base-branch 9256cefe3c4a27f08e56477189fc271747a67ad8 --head-ref HEAD --target-base master --publication-material` all pass cleanly.
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`

## Local task and commitment failure injection

The isolated SQLite fixture rejects the generated commitment write after task insertion and verifies that the task and creation event both roll back. It exercises a title at the UTF-8 byte boundary, distinguishes missing projection from absent canonical commitment, and checks that applying recovery twice yields one commitment and one canonical federation event.

## Scoped Local knowledge correction acceptance (#2045)

`tests/agent_rpc_suite.rs::local_correction_is_shared_across_worktrees_and_scoped_to_its_repository`
uses the normal Local CLI and RPC entrypoints in independently claimed Git
worktrees. A fresh reader resolves the active correction on its matching path,
can inspect the superseded record, and receives the same advisory packet on
replay. An unrelated path produces an empty knowledge result. The same reader
identity resolves a separate Local repository's own positive-control record
when it supplies the same path and query. The test exercises Local custody and
default repository isolation through ordinary CLI subprocesses.

## Action admission conformance, causal execution witness proofs, and assurance mutation coverage (#2031, #1964, #2032)

- `tests/action_admission_2031.rs` verifies: (1) core Invariants 1, 2, and 3 including `GHSA-w5fx-fh39-j5rw` cwd/symlink confinement, `#2032` tainted egress denial, remote publication forge-protection gating, and single-variable custody-generation rotation; (2) compiled `decapod rpc` provenance qualification proving caller-supplied `policy`, forged `operator_override`, forged `decision`, fabricated `host_observation`, unmediated host writes, fabricated OCI metadata, and real external decoy OCI containers can never produce authoritative admission or `governed_ready = true`; (3) durable daemonless nonce replay across separate OS processes via `decapod.db::request_dedupe`, live `decapod todo release` + `claim` + `renew` lease-generation rotation, and 4-way concurrent OS-process reconciliation race serialization (`concurrent_reconciliation_serializes_atomically_with_single_winner`) yielding exactly one winner; (4) real kernel-witnessed `action.execute_confined` positive and negative controls across atomic host-mediated writes (`observed_host_mediated`) and live rootless `podman`/`docker` OCI containers (`observed_oci_isolation` with live runtime `inspect` verification, TOCTOU pre-launch mismatch refusal, pre-exec drift refusal, post-exec unmediated tamper refusal, and `/proc/net/route` + `--read-only` isolation probes), alongside cooperative hook + `sh -c` and direct raw `git commit` bypasses; and (5) `#2032` durable cross-restart/handoff worktree taint propagation (`durable_provenance_aware_egress_2032_survives_restart_handoff_and_allows_narrow_db_override`), target-fingerprinted live DB override narrowing, and offline false-positive recovery.
- `tests/security_guarantee_assurance_1964.rs` verifies `docs/security-assurance-matrix.md` coverage (`#2031`, `#2032`, `#2130`, `#2047`, `action.execute_confined`, `KernelExecutionWitness`, `DurableFlowTaintRecord`) and drift guards across `README.md`, `SECURITY.md`, `docs/security-assurance-matrix.md`, `docs/publication-admission-acceptance.md`, and `bindings/typescript/README.md` (zero unqualified absolutes and zero em-dashes), executes `#2047` four-question cross-epoch negative/positive controls, and enforces isolated single-fault mutation checks `RULE-ADMISSION-CWD-012`, `RULE-ADMISSION-TOCTOU-013`, `RULE-ADMISSION-ENFORCEMENT-014`, `RULE-FOUR-QUESTION-EPOCH-015`, `RULE-ADMISSION-PROVENANCE-016`, and `RULE-ADMISSION-WITNESS-017` against `src/decapod/core/action_admission.rs`.

### Independent Cloud consumer and library proof

GitHub Actions records the offline Cloud fixture results separately from the full feature-enabled Rust library suite. The existing required Tests (core) check still requires the library result. Both jobs upload independent measured evidence tied to the same candidate.

### Local session lease reconciliation

The Local regression checks the stored lease lifecycle and deadline, the typed `todo work-claim` response, and preservation of peer custody after checkout expiry. It also checks explicit release and older unassigned rows with retained deadlines.

## Managed `AGENTS.md` shared-substrate editorial contract verification (#2191)

- `src/decapod/core/assets.rs::validation_contract_tests::canonical_agents_template_communicates_shared_substrate_within_budgets` enforces the accepted `origin/master` size ceilings (`<= 16,164` UTF-8 bytes, `<= 2,073` whitespace-delimited words, `<= 120` rendered lines; measured candidate: 16,160 UTF-8 bytes, 2,054 words, 118 body lines / 120 rendered lines), verifies the managed-contract peer scope and Decapod-recorded persistence wording, and verifies `previous_prompt_safety_template("AGENTS.md").is_some()`.
- `tests/entrypoint_correctness.rs::test_generated_agents_contract_stays_within_validation_line_budget` is reconciled to assert the updated living-specs continuity phrases (`Living specs carry your understanding forward: purpose, architecture and implementation.` and `Update relevant portions for narrow tasks, preserving project identity.`) without relaxing the 120-line budget or any semantic obligation; all 29 non-ignored `entrypoint_correctness` cases (including `test_root_entrypoints_match_scaffold_bodies_and_versioned_fingerprints` and `generated_entrypoints_preserve_request_context_without_waiving_coordination`) pass alongside `core::assets`, `core::entrypoint_integrity` (29/29), `core_tests` (99/99), `doc_alignment` (5/5), `obligation_ledger_tests` (12/12), `cli_contract_enforcement` (26/26), `entrypoint_validation_contracts`, `reversible_integration_removal_1704` (5/5), `init_config_behavior` (40/40), `cargo fmt --check`, and `cargo clippy --all-targets -- -D warnings`.
- No behavioral or psychological efficacy is claimed from this editorial contract update alone; full exact-candidate `decapod validate` with configured GitHub Actions preflights remains required for publication readiness.

## Cloud resilience integration and parity verification (#2163)

- `tests/cloud_resilience_2163.rs` verifies against local loopback HTTP mock
  servers and in-process transport fixtures: (1) pre-dispatch `503` with
  malformed, valid, and oversized `Retry-After` headers (`clamped <= 3600s`)
  recovering safe reads under `ReadRetryPolicy::bounded()` while preserving
  valid sessions across `Decapod-Cloud-Status: maintenance` windows without
  enrollment/purchase prompts; (2) post-commit lost acknowledgement failing
  closed with `unknown_mutation_outcome` (`readback_required: true`, single
  dispatch) followed by independent authoritative readback confirming a single
  committed effect; (3) custody lease bind/renewal lost-ack fail-closed and
  transient `503` readback recovery via `DactylProofControlTransport`; (4)
  revoked/stale authority (`401`/`403`) failing closed in 1 attempt without
  retry or auto-renewal; (5) CLI `--format json` and RPC JSON parity across
  `resource_limit`, `authorization_denied`, `authentication_required`,
  `service_unavailable`, `maintenance`, `retryable_read`, `state_conflict`, and
  `unknown_mutation_outcome` with zero leaked internal terms or em-dashes; and
  (6) concurrent human CLI and agent RPC workflows proving bounded retry volume
  and zero `.decapod/data/decapod.db` or `todo.db` creation across every
  failure and recovery path.

### GNU tools for the integration custody shell fixture

The executable custody fixture runs the Ubuntu workflow recipe with GNU
`sha256sum` and `timeout`. Linux runs it by default and verifies worker
cancellation and missing receipts. On other Unix hosts, the test reports its
GNU tool requirement as an ignore reason. The portable custody policy cases
still exercise artifact identity, corruption, and receipt verification.

### Refuse unbound bare Git delivery

The bare Git fixture enables delivery in accepted policy without naming an
endpoint. Exact validation and publication refuse the unbound destination,
and independent ref readback confirms the candidate branch was never written.

### Cloud account boundary fixtures

The loopback Cloud admin target covers resource limits, enrollment and signup handoff, billing and MFA outcomes, and organization readback. It checks that the Cloud fixture creates no local SQLite state.

## Preserve Local authoring custody during writer contention

The combined Rust fixture passed all five concurrent worktree scenarios and two workspace interlocks, including nested and stale-receipt controls.

## Expose bounded read-only claim health inspection

The real binary inspected a seeded Local repository, preserved the database and WAL bytes, refused an ambiguous alias and missing claim, paginated a filtered result, and refused the unsupported Cloud route before reading the retained Local store.

## Materiality-driven living spec obligations & scoped runbook retrieval verification (#2217)

- **Dedicated integration & falsification suite (`tests/spec_materiality_2217.rs`, `5/5` passed)**:
  - `fixture1_routine_internal_change_admitted_only_with_fresh_reviewed_attestation`: confirms identical unreviewed routine code changes fail `FINGERPRINT_ONLY_SPECS` across `verify_spec_materiality_or_reviewed_attestation`, `workspace::ensure_material_specs_change_in_pr`, `decapod validate --pre-build --format json`, and `intent_reconcile::reconcile_with_base`; rejects trivial/boilerplate reasons (`lgtm`, `routine change`, `no change`, `unchanged`, `ok`, `n/a`); admits the exact same routine change with zero authored spec prose churn once fresh substantive `unchanged-with-reason` reviews are recorded.
  - `fixture2_material_contract_changes_reject_falsified_unchanged_with_reason`: confirms `.decapod/config.toml` `[custody]` isolation edits and public `schemas/*.schema.json` + `src/cli.rs` edits fail closed with `SPEC_MATERIALITY_CONTRADICTION` under `unchanged-with-reason`, while explicit `requires-decision` -> `resolve-spec-review --decision-ref` human resolution is lawfully admitted.
  - `fixture3_post_review_edit_or_base_advance_fails_stale_spec_review`: confirms uncommitted edits, committed edits, and upstream `master` base advancement all immediately invalidate reviews with `STALE_SPEC_REVIEW`.
  - `fixture4_no_path_name_only_exemption_negative_control`: confirms operational scripts (`scripts/bump_image.sh`) fail unreviewed pre-build checks and require `OPERATIONS.md` review, and neither `Dockerfile` base image bumps nor `.github/workflows/ci.yml` step tweaks can bypass `SPEC_MATERIALITY_CONTRADICTION`.
  - `fixture5_scoped_provenance_bound_runbook_retrieval_and_legacy_stability`: confirms `context.capsule.query` with `--scope operations` / `runbooks` / `specs` returns only the targeted authored runbook section (`2345` B full spec -> `323` B scoped snippet, `86.2%` byte reduction), strips auto-generated attestation blocks, preserves fenced bash `#` comments, binds `spec_input_hash`, `repo_signal_fingerprint`, `source_hash` (`material_body_hash`), and `authored_repository_context` provenance, and preserves deterministic hashes on legacy `core|interfaces|plugins` scopes.
- **Regression & hygiene suites**: `context_capsule_cli` (`5/5`), `context_capsule_rpc` (`8/8`), `context_capsule_schema` (`7/7`), `intent_reconciliation_rpc` (`2/2`), `project_spec_authoring` (`2/2`), `spec_conformance` (`15/15`), `--lib` (`plan_governance`, `project_specs`, `docs`, `intent_reconcile`: `82/82`), `--lib publication::tests` (`44/44`), `cargo fmt --all -- --check`, and `CLIPPY_CONF_DIR=.config cargo clippy --all-targets -- -D warnings` all passed with 0 failures and 0 warnings.

## Qualified native Rust library seam verification (#2214)

- **Reproducible compatibility baseline (`origin/master` `a6473d36b`, `v0.174.3`, before edits)**:
  - `tests/activation_conformance.rs`: `2/2` passed; `tests/agent_interop_conformance.rs`: `14/14` passed; `tests/init_reconciliation.rs`: `5/5` passed; `tests/interop_conformance.rs`: `13/13` passed (`34/34` total).
- **Post-change verification (`cargo fmt --all -- --check`, `CLIPPY_CONF_DIR=.config cargo clippy --all-targets -- -D warnings`, `cargo build --example embedded_host`)**:
  - Zero formatting issues, zero clippy warnings across all targets, and standalone `examples/embedded_host` builds cleanly against the `decapod` library crate.
  - Regression parity: `activation_conformance` (`2/2`), `agent_interop_conformance` (`14/14`), `init_reconciliation` (`5/5`), `interop_conformance` (`13/13`), `advertised_rpc_sessions_match_the_actual_entry_guards` (`1/1`), `core::interop` (`25/25`), and `core::library_seam` (`3/3`) all pass with zero regressions.
  - Conformance & parity suite (`tests/native_embedding_2214.rs`, `6/6` passed):
    1. `standalone_binary_free_embedded_host_lifecycle_and_cold_continuation`: runs compiled `embedded_host` under a sanitized `PATH` with zero `decapod` executable on `PATH`, exercising discovery, Local init, caller-isolated session, task custody, isolated worktree, orientation/context/observation, real failed check and repair, fail-closed unverified `todo.done` (`TODO_DONE_REFUSED`), and cold continuation by a second caller (`TASK_CLAIM_CONFLICT`).
    2. `concurrent_multi_repo_and_competing_claim_isolation`: verifies concurrent atomic first-use `initialize_project_library`, cross-repo session/DB isolation, single-winner competing `todo.claim` exclusivity, and zero process `cwd` or env bleed.
    3. `cli_rpc_vs_native_library_decision_parity`: verifies parity across admitted ops (`interop.drift.check` `clean=true`), stale/unconfigured proof refusal, missing/wrong/revoked session refusal, uninitialized repo refusal, malformed config refusal, `CANCELLED_PRE_EFFECT` zero-write cancellation, and incompatible version/profile negotiation.
    4. `host_security_boundary_and_negative_controls`: verifies zero writes on read-only (`0o555`), symlink-escape untrusted, `opt_out`, and `dry_run` directories, non-execution of untrusted repo hooks/Makefiles, prompt injection blocking, label/field-smuggling non-authority, and authored `AGENTS.md` preservation.
    5. `backward_compatibility_and_mixed_version_interoperability`: verifies `decapod init` -> native library and `initialize_project_library` -> standalone `decapod` CLI + generated `AGENTS/CLAUDE/GEMINI/CODEX.md`, plus `StaleOrIncompatible` and `CloudAuthRequired` discovery.
    6. `measured_native_vs_subprocess_ipc_overhead` (`N=15` calls on the same Local fixture): `schema.get` `0.072 ms/call` native vs `10.848 ms/call` subprocess (`151.0x`), `interop.manifest` `196.080 ms/call` native vs `1273.714 ms/call` subprocess (`6.5x`). Transport microbenchmarks measure process-spawn and IPC overhead only and never infer model reasoning or governance outcome improvements.

The supported native and external workspace fixtures run together. The public curl quota fixture preserves its response and redaction assertions while creating separate synthetic executables for success and rate-limit responses.

## Keep Cloud security evidence separate from retained Local storage

The linked-checkout fixture preserves retained Local bytes across Cloud cutover and requires hosted evidence for mandatory execution witnesses. The existing Local action admission suite covers the Local checks.

## Linux setup proof artifacts

The Linux Bazel setup executable omits debug sections to fit the authenticated archive’s existing member limit. The archive tests exercise the accepted limits and identify whether the compressed or expanded size exceeded its bound. Hosted proof must validate the exact provider output before publication.

## Host signer stream mode

The native socket regression sets an accepted stream to nonblocking mode before the production handler runs. It checks that the handler enables blocking reads with read and write idle timeouts and returns the existing typed invalid-request result. The authenticated loopback custody suite covers ordinary Cloud relay admission.

## Pinned mdBook installation

Deploy Docs checks the pinned Linux mdBook archive before exposing its executable to later steps. A transient response can recover within the request retry limit. Unavailable and corrupt archives leave the runner path untouched.

## Material project configuration changes

Materiality checks parse both project configuration files as complete TOML documents. They identify changed contract sections, including `[proof]`. An unreadable document retains the conservative spec review requirement.

## Release-bound semantic inventory & adversarial conformance verification (#2277 Phase 1)

- **Live SQLite runtime catalog conformance (`tests/datastore_contract.rs`, `tests/single_datastore.rs`)**: Initializes all 13 active local subsystems plus `storage_scope`, `storage_compaction`, `events::ensure_tables` (`legacy_event_imports`), `migration::check_and_migrate`, and lazy `request_dedupe` (via `action_admission::execute_mediated_workspace_write`), removes hardcoded table-count assertions, and asserts exact catalog equality against `docs/datastore-v2/logical_contract_v1.json` across all 36 tables (column names, SQLite types, `not_null`, `pk_ordinal`, `default_sql`, primary keys, foreign keys, explicit indexes, partial `WHERE` predicates, `UNIQUE` constraint sets, live SQLite write-boundary triggers, canonical `inventory_digest`, semantic entity descriptors, multigraph relationships, non-DB artifacts/exclusions, canonical paths, and `core::cloud_parity_matrix` operation coverage with zero stale `.decapod/data/todo.db` carriers).
- **Adversarial `#2277` conformance suite (`tests/semantic_inventory_conformance_2277.rs`, 10 tests)**: Verifies cross-repo and cross-entity-kind ID overlap non-auto-linking, unresolved `tasks.depends_on` vs FK-enforced `task_dependencies`, secondary `task_owners` non-custody (`reason = "not_assignee"`), mismatched `tasks.revision` (`stale_task_revision`) / `lease_generation` / candidate / policy binding drift, identical `seq` across streams with equal/out-of-order wall clocks and gapped rowids, cycles in `obligation_edges` and `node_edges` without advisory elevation, revoked/expired `approvals` and abandoned `decisions` never conferring proof, lossless read of legacy records missing `provenance`, stale poisoned `health_cache` ignored by `health::get_health`, and strictly read-only byte-preserving `storage_inventory::inspect` / CLI `data database inspect` + `todo list` reconstruction parity.
- **Explicit scope boundary**: Local SQLite runtime catalog conformance is verified against `v0.181.6` (`fd602825c`); hosted PostgreSQL catalog verification remains explicitly pending (`local_runtime_catalog_verified_remote_postgres_catalog_pending`). Remote CI (`decapod validate`) executes on the committed candidate before any PR creation.

## Portable source-CI policy fixtures

The carrier fixture compares canonical paths when checking the executor location. Linux x86-64 execution cases stay on that architecture. The policy asserts unsupported-platform refusal on ARM64. The fixture passed 60 applicable macOS tests and 65 native Linux ARM64 tests.

## Synthetic Git and GitHub CLI fixture writes

The request-failure tests write their synthetic Git and GitHub CLI scripts in a child process. The writer finishes before the test executes the fixture, so the parent cannot pass a writable descriptor to another fork. The focused suite covers retry, cache, quota, and request refusal.

## GitHub workflow and run metadata recovery

An authenticated validation read for GitHub workflow or run metadata can retry a classified temporary response once within the original request budget. The retry checks authorization again and retains the existing immutable source, workflow, run, and attempt validation. Access denials, cancellation, and output limits terminate the read. Foreign or superseded runs remain ineligible as proof.

### Incomplete GitHub custody upload observations

For a required job already reported successful in the authenticated GitHub
attempt, source custody may recheck the same attempt's jobs once if its upload
step is absent or still pending. The recheck preserves the existing deadline,
job identity, other job evidence, and original archive inventory. It accepts
only one completed, successful upload step. The archive and its inner
producer evidence still require independent verification.

### Datastore inventory qualification and package versions

The logical datastore inventory names the release and accepted source that
qualified it. The conformance test pins that pair and independently checks
the live SQLite schema, format versions, and canonical inventory digest.
A package-only version bump preserves the reviewed inventory identity.

### Paired release workflow fixtures

The accepted-executor fixture copies both released workflow definitions
into its repository. The Bazel release policy test declares the image
workflow as a compile input and runfile. These tests cover the same tag
ownership and publication graph through Cargo and sandboxed integration.

### Mixed workspace reclamation

The convergence fixture gives the collector 32 live build outputs and
more than 100 workspaces, including 32 dirty linked worktrees that
precede an eligible checkout. It holds a competing collector lease and
then makes ordinary agent initialization calls in separate processes.
The regression checks that the eligible checkout is removed, its
physical reclamation receipt survives, and the protected files remain.
A separate fixture exercises a corrupt lifecycle record with Cloud
configuration and checks that GC exits before evaluating candidates.

### Standalone Git uniqueness regression

The fixture compares a clean integrated standalone clone with clones
holding a private reference, an annotated tag absent from the canonical
ref inventory, and a commit visible only in another branch's reflog.
Only the clean clone is retired.

### Historical standalone integration regression

The fixture rebases a two-commit change from a no-local clone while retaining
separate object stores. It checks removal of the whole eligible clone and
persistence of its reclamation receipt. A second case changes whitespace
in an otherwise similar squash and verifies that the unique checkout remains.
### Recoverable standalone Git index regression

The disposable clone fixture stages 1,016 deletions and leaves the same
paths on disk. Reclamation removes the exact clone and retains its
original index. The same overlap with one different file preserves the
second clone and its unique bytes.

## Native snapshot references under concurrent work (#2325)

The native execution integration fixture advances an unrelated remote-tracking ref during real bundle preparation, then separately advances a tag and the accepted target. All existing bounded snapshot, material-identity and fail-closed checks continue to run.

## Rollout for shared Rustup download recovery (#2241)

The controller recognizes the exact reviewed retry action at its registered GitHub Actions carrier path. The controller release precedes activation. Required checks, exclusions, stages, and tracked carrier modes remain bound to the accepted validation contract.

## Single-Resolution Cloud Backend Classification in `validate_all` (#2136, #1400)

- **Root cause of prerequisite smoke latency (`src/decapod/core/validate.rs`)**: `validate_all` already computes `is_cloud_backend` once at entry via `DbBroker::new(&store.root).is_cloud() || cloud_workspace::is_cloud_project(working_root)`, yet 13 per-gate functions (`validate_database_schema_versions`, `validate_health_cache_integrity`, `validate_policy_integrity`, `validate_knowledge_integrity`, `validate_lineage_hard_gate`, `validate_watcher_audit`, `validate_archive_integrity`, `validate_control_plane_contract`, `validate_federation_gates`, `validate_markdown_primitives_roundtrip_gate`, `validate_obligations`, `validate_lcm_immutability`, and `validate_lcm_rebuild_gate`) previously re-evaluated `DbBroker::new(&store.root).is_cloud()` whenever `is_cloud_backend == false`, spawning redundant `resolve_accepted_project_config` Git subprocesses per gate (~80 ms each on Local repositories).
- **Preserved proof & timeout bounds**: Reusing the already-computed `is_cloud_backend` parameter eliminates all 13 redundant per-gate Git subprocess chains on Local runs without altering any validation gate semantics, Cloud zero-SQLite isolation, production 10-second worker timeout, or `tests/validate_termination.rs::validate_smoke_runtime_is_bounded_without_contention` assertions.

## Tear Composed-Contract Seam Verification & Exact Replay (#2382 follow-up, coordinated with #2400 and #2147)

- **Composed seam contract (`src/decapod/core/tear_pilot.rs`)**: Extends the separate Tear verification lane (`decapod.tear-composed-seam.v1`) without adding providers, `Cargo.toml` dependencies, or default validation gates. Exercises two real Decapod Local SQLite components together — Component A (`tasks` + `task_owners` custody lease & generation authority via `claim_task_with_lease`) and Component B (`request_dedupe` payload-bound receipt store) — and checks `INV-SEAM-RECEIPT-GENERATION-BOUND` independently alongside standalone component invariants (`INV-COMPONENT-A-SINGLE-OWNER-MONOTONIC-GEN`, `INV-COMPONENT-B-RECEIPT-PAYLOAD-INTEGRITY`).
- **Explicit specification & non-conflated method taxonomy (`ComposedContractSpecification`, `TearAssuranceMethodTaxonomy`)**: Records state/transition domains, preconditions, postconditions, component and seam invariants, bounded weak-fairness assumptions, exact schedule/step/shrink/time bounds, exercised real-vs-stand-in implementation scope, and explicit fail-closed refusal semantics (`SEAM_STALE_CUSTODY_GENERATION_REFUSED`, `BROKER_DEDUPE_PAYLOAD_MISMATCH`, `TEAR_SEAM_ZERO_BOUNDS`, `TEAR_SEAM_UNCONTROLLED_BOUNDARY`, `TEAR_SEAM_TOKEN_INVALID`). Explicitly distinguishes `ExhaustiveFiniteModel`, `BoundedExploration`, `SampledCheck`, and `TheoremProof` with `asserts_universal_production_correctness = false` and `grants_validation_readiness = false`.
- **Positive, deliberately defective synthetic, and adverse controls (`tests/concurrency_state_machine_2174.rs::tear_2382_composed_seam_fenced_passes_and_buggy_fixture_exposes_seam_failure_with_replay`)**: Verifies that `TearSeamImplementation::FencedDecapodSeam` holds across bounded schedules, while the deliberately defective synthetic fixture `TearSeamImplementation::BuggyUnfencedReceiptReplay` passes all standalone Component A and Component B checks (`component_a_standalone_passed = true`, `component_b_standalone_passed = true`) yet violates `INV-SEAM-RECEIPT-GENERATION-BOUND`, delta-minimizes the counterexample to `<= 5` operations, emits a SHA-256-checked `tpbt1_decapod_seam_` replay token, and deterministically reproduces the exact violation on fresh replay (`replay_composed_seam_token`). Zero bounds, uncontrolled external effects boundaries, and tampered tokens fail closed.

### Exact-head workspace association fixture (#2034)

`tests/workspace_gc_storage_2034_2035.rs::owned_standalone_reclamation_recovers_exact_head_after_branch_rename` drives `decapod workspace gc --json` through a local GitHub CLI fixture covering a missing branch association (`pr list -> []`), an exact-head association via `commits/{head}/pulls?per_page=100`, ambiguity rejection (two matching PRs), foreign fork-repo rejection, and ledger-owned active-task preservation when the claimed task ID appears in neither the checkout path nor the branch name.

The workspace retirement regression exercises the Propodus v1 response shape
with an exact current fence, an older fence, a foreign project, a missing or
ambiguous fence, an unrevoked reclaimed row, and an unreadable local record.
The hosted receipt is submitted only after the exact eligible checkout is
removed, and the Cloud fixture verifies that no shadow SQLite store is created.

Supplemental Cargo builds and worker programs use synchronous free-space checks
in the bounded native process owner. The locked Rust fixture verifies that a
candidate cannot lower the accepted reserve and that an accepted zero allows the
same worker to compile. The subprocess fixture crosses a simulated reserve while
running and verifies that the child is terminated and reaped.

### Concurrent workspace allocation

Hold the repository admission lease and exercise both the linked
worktree and standalone clone creation paths. Neither contender creates
a checkout while the lease is held. Releasing it permits a retry.
The linked worktree control also verifies reuse while another allocation
holds the lease, and the standalone control checks independent Git
object storage.

## Complete evaluation denominators, timeout persistence, and linked-worktree gate proofs (#2415)

- `tests/eval_kernel.rs::eval_2415_mixed_success_and_sixth_judge_timeout_blocks_required_gate_validate_and_publish` reproduces the 6/6 baseline pass vs 5/6 candidate pass + 6th judge timeout regression, proving durable timeout verdict archival, non-zero `judge_timeout_failures` and complete `denominator_runs = 6` reporting, non-zero required gate failure (`--mark-required`), `validate_eval_gate_if_required` and `verify_eval_gate_for_publish` blocking, failure-bucket retention, explicit retry preserving prior timeout history, idempotent duplicate replay, post-retry green gate, and post-aggregation deletion detection (`EVAL_AGGREGATE_STALE_EVIDENCE`).
- `tests/eval_kernel.rs::eval_2415_all_timeout_missing_malformed_legacy_and_variant_isolation_fail_closed` verifies unrelated third-variant isolation, `EVAL_RUN_IDENTITY_CONFLICT` on run reassignment, all-timeout partial aggregate persistence with `EVAL_AGGREGATE_NO_JUDGED_RUNS`, distinct accounting across `judged_pass`/`judged_fail`/`pending`/`malformed_input`/`unavailable_evidence`, legacy `1.0.0` aggregate refusal (`EVAL_AGGREGATE_COVERAGE_UNVERIFIABLE`), and unchanged behavior when no eval gate is configured.
- `tests/unit/core/workspace_tests.rs::verify_eval_gate_for_workspace_enforces_governance_root_gate_in_linked_worktree` proves linked Git worktrees enforce a failing required eval gate stored in the governance root's `.decapod/data/eval/gate.required.json`.

## Horizon-1 Foundations Verification: Remote Todo Parity, Zero-Config Discovery, and Intent Intake (#2445, #2458, #2464)

- **Horizon-1 end-to-end integration suite (`tests/horizon1_parity_discover_intake.rs`, `3/3` passed)**:
  - `issue_2445_remote_todo_parity_and_missing_schema_fail_closed`: verifies lossless remote Dactyl round-trip of `ref`, `component`, `depends_on`, `blocks`, and `intent_anchor` across `add_task`, `get_task`, `claim_task_with_options`, and `list_tasks_readonly_bounded`; verifies `DactylRemoteTaskReadAdapter` returns remote tasks without leaking a poisoned local SQLite row; verifies `REMOTE_TODO_SCHEMA_INCOMPATIBLE` fail-closed rejection when a remote schema omits parity columns; verifies offline/unauthorized Cloud `read_tasks_readonly_for_backend` emits `CLOUD_DATASTORE_READBACK_UNAVAILABLE` (`BackendUnavailable`, `implicit_fallback_occurred = false`); and verifies cross-scope requests emit `REMOTE_OBSERVE_SCOPE_MISMATCH` (`ScopeMismatch`).
  - `issue_2458_discover_committed_tree_determinism_zero_secrets_and_observe_rpc`: verifies byte-for-byte deterministic committed-tree scanning (`decapod.discover.v1`), explicit `(repo_id, commit_sha, hash_alg, branch, tag)` anchoring, exclusion of untracked files and sensitive committed files (`.env`, `*.pem`), key-name-only extraction from `.env.example` with zero leaked secret values, detection of languages, Cargo workspace members, Go/Node manifests, CI workflows, IaC/deployment definitions, database migrations, OpenAPI/Protobuf/GraphQL specs, static CBOM algorithms, non-destructive bootstrap config suggestions (`written_to_disk = false`, `mutations_performed = 0`), `decapod.causal-graph.v1` seed generation, and parity across `decapod discover --format json` and `dispatch_observe_rpc_op("observe.discover")`.
  - `issue_2464_intent_intake_uri_parsing_prompt_safety_and_cli_rpc_timeline`: verifies strict canonical URI parsing across all seven schemes (`github:`, `jira:`, `linear:`, `gitlab:`, `shortcut:`, `servicenow:`, `prompt:<sha256>`), fail-closed prompt-safety rejection (`INTENT_INTAKE_PROMPT_SAFETY_BLOCKED`) before any task mutation, `decapod todo --external-intent-uri ... add/show/list`, RPC `intent.intake`, `observe.timeline` `external_intent_uri` projection, and read-only `decapod.intent.proof-projection.v1` generation (`outbound_mutation_performed = false`).
- **Contract, observability, Cloud, and unit regression coverage**:
  - `tests/datastore_contract.rs` (`6/6`), `tests/observability_projections.rs` (`20/20`, including `source_provenance_2394` after removing double `sha256:` prefixing in `source_provenance.rs`), `tests/doc_alignment.rs` (`5/5`), `tests/interop_conformance.rs` (`13/13`), `tests/contract_conformance.rs` (`12/12`), `tests/constitution_claims.rs` (`4/4`), `tests/spec_conformance.rs` (`15/15`), `tests/substrate_integrity.rs` (`9/9`), `tests/agent_rpc_suite.rs` (`7/7`), `tests/rpc_golden_vectors.rs` (`6/6`), and `tests/trajectory_docs.rs` (`5/5`).
  - Cloud and parity regression suites: `tests/cloud_supabase_boundary.rs` (`57/57`), `tests/cloud_cli_boundary.rs` (`6/6`), `tests/cloud_command_path.rs` (`3/3`), `tests/cloud_cutover_2176.rs` (`3/3`), `tests/cloud_dactyl_boundary.rs` (`2/2`), `tests/cloud_dpop_e2e_1878.rs` (`5/5`), `tests/cloud_tenancy_parity_1895.rs` (`3/3`), `tests/cloud_todo_resume_wire.rs` (`3/3`), `tests/shared_state_semantics_1247.rs` (`10/10`), `tests/supabase_service.rs` (`3/3`, `4 ignored`).
  - Targeted unit tests: `core::dactyl_todo` (`6/6`), `core::cloud_parity_matrix` (`2/2`), `core::todo` (`99/99`), `core::interop` (`30/30`), `core::library_seam` (`3/3`), `core::rpc` (`2/2`), `core::observability_projections` (`2/2`), and `unavailable_policy_trust_blocks_automatic_session_issuance` (`1/1`), plus `cargo fmt --all -- --check` and `CLIPPY_CONF_DIR=.config cargo clippy --all-targets --all-features -- -D warnings` (0 warnings).

### Causal Graph (`#2446`) and Zero-Write Inquisition (`#2447`) Verification

`tests/causal_graph_inquisition_2446_2447.rs` verifies end-to-end deterministic behavior and epistemic invariants:
- **Dual-hash anchoring & rejection**: `dual_hash_revision_anchor_sha1_sha256_and_unanchored_sha_rejection` validates 40-hex SHA-1 and 64-hex SHA-256 anchors, rejects abbreviated/uppercase/all-zero/mismatched SHAs explicitly as `unanchored_sha`, and verifies explicit unanchored runtime signal honesty.
- **6-stratum taxonomy & observation ingest security**: `taxonomy_covers_all_entities_and_six_strata_with_bitemporal_facets` and `observation_ingest_seam_enforces_security_authority_externalization_ttl_and_unanchored_honesty` verify all 6 strata and canonical causal entities, bi-temporal `TemporalFacets`, `CryptographicBinding`/`ExternalObservation` relation bases, secret-redaction rejection (`OBSERVATION_SECRET_DETECTED`), `grants_readiness = 1` rejection in both Rust (`OBSERVATION_AUTHORITY_VIOLATION`) and SQLite DDL (`CHECK(grants_readiness = 0)` on `external_observations` and `causal_edges`), TTL/payload bounds, and `storage_components` externalization.
- **5 Native Inquisitions & epistemic honesty**: `causal_graph_and_all_five_inquisitions_cover_honesty_abstention_and_first_broken_link` validates `inquisition.impact` blast-radius rings + `STRUCTURAL_OBSERVATION_ABSENT` + `unmapped_changed_paths`, `inquisition.coverage` 6-bucket partition + exact integer denominators + zero synthetic percentages + zero-denominator abstention, `inquisition.root_cause` temporal/scope/metric invariants + counterevidence retraction + `CauseUnknown` abstention, `inquisition.delivery_chain` 8-link independent grading + deterministic `first_broken_link` pinning, and `inquisition.handoff` zero-transcript `PortableContextBundleV2` carrying ADR `rejected_alternatives` and `lesson -> regression_task` closures.
- **Physical zero-write & deterministic replay proof**: `strict_zero_write_invariance_across_cli_rpc_mcp_capabilities_and_capsule` asserts byte-for-byte SHA-256 identity across every repository file, `.decapod/governance.json`, and SQLite/WAL/SHM file before and after executing all 5 inquisitions through CLI (`decapod inquisition` & `decapod observe inquisition`), RPC (`inquisition.*` & `observe.causal_graph`), MCP stdio (`decapod_inquisition_*`), `decapod capabilities --format json`, and `DeterministicContextCapsule` embedding, plus identical `result_digest` on replay.

### Cross-Principal Peer Collaboration Qualification (`#2681`)

- **Disposable-repo end-to-end & adversarial suite (`tests/peer_collaboration_2681.rs`)**:
  - `positive_cross_principal_two_paths_and_guarded_publication`: exercises two independently authorized principal sessions executing two different paths to the same intent via real `decapod` CLI binaries (`session acquire`, `todo add/claim/comment/get`, `data federation add`, `obligation add/list`, `workspace ensure`, `rpc --op peer.request.propose|list`, `rpc --op peer.integration.evaluate`), verifies actor provenance on comments/obligations, proves proposals/notes never grant custody/publication/authority, rejects direct unvalidated trunk push on the disposable bare remote (`PROTECTED_TRUNK_DIRECT_PUSH_DENIED`), and admits guarded promotion only with exact `(composed_head_sha, composed_tree_sha)` verification.
  - `concurrent_gap_reconciliation_and_green_local_broken_integration_counterexample`: verifies concurrent `peer.gap.propose` + `peer.gap.reconcile` deduplication (`DuplicateMerged`) with multi-actor/multi-principal provenance, `ConflictExplicitUncertainty` preservation, refusal of intent-rewrite/authority-grant attempts, and the green-local / broken-integrated counterexample (`GreenLocalBrokenIntegration` + `LocalChecksInsufficientAlone`), plus `StaleComposedCheckBinding`, `OmittedAcceptedBehavior`, and recovery on exact fixed `(head_sha, tree_sha)`.
  - `adversarial_matrix_forged_sender_revocation_stale_lease_cross_scope_and_cold_recovery`: exercises wrong `DECAPOD_SESSION_PASSWORD` (`INVALID_SESSION: AGENT_IDENTITY_FORGED`), spoofed `--agent` on `todo claim|renew|yield`, spoofed `--actor` on `data federation add`, spoofed `proposer_actor` on `peer.request.propose`, concurrent CAS claim race (strictly 1 winner), stale lease expiry (`LeaseExpired`) & stale `expected_revision` (`REVISION_CONFLICT`), cross-scope path denial (`GRANT_PATH_DENIED`), mid-flight `peer.request.withdraw` + `todo.delegation.revoke` (`GRANT_DELEGATION_REVOKED` / `PEER_REQUEST_WITHDRAWN`), unsubstantiated impossibility downgrade (`DowngradedToHypothesis` / `ReportedByOtherActor`) vs substantiated `DurableExplicitBlocked`, and cold session replacement recovery (`peer.state.recover`) by a fresh third principal session (`agent-principal-c`).
  - `required_results_completeness_gate_prevents_partial_discharge_2895`: verifies `#2895` end-to-end (including via `decapod rpc --op peer.integration.evaluate`) that accepted intent requiring two distinct results denies discharge when only one valid result + passing composed check is submitted, rejects duplicates/optional results filling the gap, blocks superseded or stale candidates, admits authorized replacement and explicit conflict resolution, preserves order-invariant verdicts and `verdict_digest`, blocks failed composed checks even when both required results are present, rejects unauthorized intent-shrinking amendments, and distinguishes optional results, authorized intent changes, and missing required inputs in `RequiredResultsDiagnostics`.
- **Unit & parity tests**: `core::peer_collaboration::tests` (5 tests), `core::effective_grant::tests::delegation_revocation_fences_child_and_prevents_subdelegation`, `explicit_wrong_session_password_fails_closed_without_auto_acquire`, `advertised_rpc_sessions_match_the_actual_entry_guards`, `core::interop::tests`, and `tests/todo_enforcement.rs`.
- **Evidence boundary disclosure**: CLI commands and RPC handlers run against the compiled `decapod` binary across isolated OS processes; bare-remote `pre-receive` hook and local principal IDs simulate forge branch protection and federated IdP identities, while container workspace isolation is disabled inside the disposable test fixture (`--no-container-workspaces`) and verified separately by host/CI container suites.

### Offline Research & Conformance Corpus Reconciliation (#2862, #2889)

- `docs/research/verify_research_packages.py::check_manifest` enforces raw `.jsonl`/`.log` transcript binding on all agent session metrics in `docs/conformance/*.json`, while admitting `source_regression.test_elapsed_seconds` only when directly bound to valid 64-hex `stdout_sha256` and `stderr_sha256` digests of the `cargo test` output streams (`docs/conformance/ibm-bob-codex-controls-v0.207.json`).
- `tests/test_research_packages.py::PublicEvidence::test_source_regression_clock_requires_stdout_and_stderr_digests` verifies fail-closed rejection when either output stream digest is absent, when non-clock session metrics appear under `source_regression`, or when `elapsed_seconds` appears under `live` without a transcript.
- Cross-branch verification (`tests/unit/core/research_claims_tests.rs`, `src/decapod/core/validation_history.rs`, `tests/witness_virtiofs_recovery_2885.rs`, `tests/entrypoint_0206_upgrade_2883.rs`, `tests/local_preflight_2848.rs`, `tests/scoped_containment_2880.rs`, `tests/peer_collaboration_2681.rs`, `tests/marketplace_agent_checkout.rs`, `tests/memoria_cli_integration.rs`, `tests/plugins/policy.rs`, `tests/observability_projections.rs`, `tests/entrypoint_validation_contracts.rs`, `tests/source_ci_profile_policy.rs`, `tests/trust_egress_gate.rs`, `tests/doc_alignment.rs`, and `tests/docs_manifest_parity.rs`) confirms all 11 consolidated branches pass together with zero clippy warnings and exact workflow/config custody digests.

<!-- decapod:capability-overlay:background-processing:start -->

Generated capability obligations: `background-processing` is declared for this project. These are decisions and proof requirements, not claims of implemented behavior. Resolve each against project source and tests; record unsupported or non-applicable mechanisms explicitly.

## Background Processing Validation Overlay

### Duplicate Delivery Tests
- Test repeated delivery against the declared duplicate-handling semantics, including side effects and limitations
- Idempotency key verification
- Verify the declared delivery guarantee; do not claim exactly-once behavior without proof

### Retry Tests
- Configured retry/backoff policy verified
- Configured retry bound or unbounded policy verified
- Poison-work handling verified when the project declares it

### Shutdown Tests
- Graceful drain on signal
- In-flight job completion or safe requeue
- Verify the declared durability and loss boundary on forced termination; record unsupported guarantees
<!-- decapod:capability-overlay:background-processing:end -->

<!-- decapod:capability-overlay:persistent-state:start -->

Generated capability obligations: `persistent-state` is declared for this project. These are decisions and proof requirements, not claims of implemented behavior. Resolve each against project source and tests; record unsupported or non-applicable mechanisms explicitly.

## Persistent State Validation Overlay

### Migration Proof Command
- Configure `repo.migration_validation.command` and its arguments as the executable migration proof; file presence is not proof
- The configured command MUST define its working directory, timeout, expected exit code, and evidence output

### Migration Tests
- All migrations MUST have integration tests
- Rollback procedures MUST be tested
- Data integrity checks post-migration

### Persistence Integration Tests
- Repository abstraction tested against real database
- Transaction boundary tests
- Concurrency conflict tests
- Data integrity validation after recovery
<!-- decapod:capability-overlay:persistent-state:end -->

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- CI workflows (12): `.github/workflows/cascade-upgrade.yml`, `.github/workflows/ci.yml`, `.github/workflows/constitution-sync.yml`, `.github/workflows/decapod-validate.yml`, `.github/workflows/docs.yml`, `.github/workflows/docs_autosync.yml`, `.github/workflows/docs_sync.yml`, `.github/workflows/emit-release-cascade.yml`, `.github/workflows/nix-flake.yml`, `.github/workflows/release-images.yml`, `.github/workflows/release.yml`, `.github/workflows/security-audit.yml`
- Integration test targets (277): `tests/acceptance/publication_admission.rs`, `tests/action_admission_2031.rs`, `tests/activation_conformance.rs`, `tests/admission_receipt_verification.rs`, `tests/agent_eval.rs`, `tests/agent_interop_conformance.rs`, `tests/agent_loop_cost_1989.rs`, `tests/agent_rpc_suite.rs`, `tests/analyze_readonly.rs`, `tests/arch_2773_local_sidecar_qualification.rs`, `tests/archived_task_exact_lookup_2811.rs`, `tests/assets_schema_contract.rs`, `tests/assurance_harness.rs`, `tests/branch_readiness_proof_1052.rs`, `tests/build_layout_policy.rs`, `tests/buildkite_native_parity_779.rs`, (+261 more)
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `bccf7876af79206f9d0d2e76e1c3e363b8906b8793e7044aa377be721ede0325`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (14 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (44 files), `bindings/` (9 files), `docs/` (4 files), `examples/` (1 files), `packages/` (4 files), `src/` (389 files), `tests/` (407 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->
