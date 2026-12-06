- Repository signal fingerprint: `70f495253c7629e70876fd6155b4023d4ff85430589ac0b7f5045317539d5d1f`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (297 files), `tests/` (311 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`

## Standing Delivery Policy Isolation & Anti-Bypass Evidence Controls (`#1981`, `#1982`, `#1983`)

- **No candidate policy self-authorization (`src/decapod/lib.rs`, `src/decapod/core/validate.rs`, `src/decapod/core/effective_grant.rs`, `src/decapod/plan_governance.rs`)**:
  - Both `[governance].main_merge` and `[governance].standing_pr_merge` are read strictly from accepted base `.decapod/config.toml` via `db_maintenance::resolve_accepted_project_config`. Any candidate branch attempt to set either beyond accepted base policy fails closed with `POLICY_SELF_AUTHORIZATION_REJECTED` (and `CandidatePolicyWideningRejected` in `effective_grant`), keeping delivery endpoint authority strictly anchored to accepted base policy.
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

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- Security/policy/auth surfaces (40): `.config/build/cargo_inputs_policy.py`, `.github/workflows/security-audit.yml`, `src/decapod/core/agent_eval.rs`, `src/decapod/core/auth.rs`, `src/decapod/core/authoring.rs`, `src/decapod/core/capsule_policy.rs`, `src/decapod/core/compositional_authority.rs`, `src/decapod/core/path_policy.rs`, `src/decapod/core/repository_policy_approval.rs`, `src/decapod/core/retrieval_attribution.rs`, `src/decapod/core/snapshot_provider/read_authorization.rs`, `src/decapod/core/trust_egress.rs`, `src/decapod/core/validation_runtime/snapshot/source_policy.rs`, `src/decapod/core/validation_runtime/snapshot/source_policy/real_compiler_tests.rs`, `src/decapod/plugins/eval.rs`, `src/decapod/plugins/policy.rs`, (+24 more)
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `754d9c3ed631abf229b161d0a47a7a1d338e56d3034e7a943ea09107f6f6255a`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (297 files), `tests/` (313 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->
