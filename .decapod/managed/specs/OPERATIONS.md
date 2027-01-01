## Operating Load-Aware Preflight & VirtioFS Timeouts (#2901), Strictly-Behind Canonical Local Targets (#2682) & Verifier Recovery (#2882, #2871)

- **Handling local preflight or containerized VirtioFS timeouts under heavy load (`#2901`)**:
  - Serialize concurrent validations on a shared host using `decapod validate --wait-for-slot` or `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS=1`. Local `cargo fmt` preflight acquires the configured slot before executing and deduplicates repeated checks on the exact same clean commit.
  - When `LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD` or `ENTRYPOINT_COMMIT_DISCIPLINE: TIMEOUT_UNDER_LOAD` fires on a heavily contended host or VirtioFS container mount, inspect load/slot concurrency and optionally raise `DECAPOD_LOCAL_PREFLIGHT_FMT_TIMEOUT_SECS` (up to `300`) or `DECAPOD_GIT_CAT_FILE_TIMEOUT_SECS` (up to `300`), then rerun `decapod validate`. Neither timeout is ever treated as a pass.
- **Operating `canonical_local_target = true` repositories under `INV-ROOT-ISOLATION` (`#2682`)**:
  - When `origin/<target>` advances after a PR merges and agents run `git fetch origin <target>` without touching the root checkout, both pre-merge `decapod validate` and post-merge `decapod todo done --validated --commit <sha>` read fetched `refs/remotes/origin/<target>` read-only while leaving `refs/heads/<target>` untouched.
  - If `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT` fires (`local_ahead_of_origin` or `diverged`), reconcile the operator checkout outside agent worktrees before revalidating or closing the task.
- **Recovering from `ACCEPTED_BASE_VERIFIER_FAILED` (`#2882`, `#2871`, `docs/agent/error-recovery.md`)**:
  - Use a 2-step monotonic fixture-pin PR (Step 1 pin backwards-compatible fixture field on base -> merge; Step 2 land fail-closed check) whenever Pass 1 fails solely due to an omitted backwards-compatible fixture field — zero `#2818` ceremony needed. Reserve `#2818` Layer B transitions (preferring `#2882`'s `--github-issue <N>` or Darkmatter Touch ID WebAuthn approval) for genuine behavioral breaks or exact-count pre-fix base assertions.

## Operating Required-Result Completeness Checks on Shared Obligations (#2895)

- **Diagnosing denied composed-integration discharge (`decapod rpc --op peer.integration.evaluate`)**: Inspect `required_results_diagnostics` alongside `violations` (`MissingRequiredResult`, `SupersededRequiredResult`, `StaleRequiredResultCandidate`, `ConflictingRequiredResults`, `UnauthorizedIntentAmendment`). `missing_required_results` lists expected inputs still lacking valid current evidence, `optional_results` separates non-required contributions, `authorized_replacements` records accepted replacements/resolutions, and `authorized_intent_changes` vs `rejected_intent_amendment_ids` distinguish principal-authorized scope changes from unauthorized attempts to drop required inputs.
- **Resolving missing, superseded, stale, or conflicting results**: Submit current evidence bound to the active `(intent_ref, base_sha, composed_head_sha)` for any missing required result, supply `supersedes_head_sha` + `authorized_replacement_ref` for authorized agent replacement, attach an explicit `ResultConflictResolution` when multiple active variants disagree, or record an explicit principal-authorized `IntentResultAmendment` when intent scope genuinely changes. Behavior-only intents with empty `required_results` continue operating unchanged without scheduling or model-selection configuration.

## Operating Scoped Containment Recovery (#2880)

- **Reconciling interrupted operations & cold replacement recovery (`#2880`)**: Before a replacement worker replays an interrupted operation, evaluate `reconcile_lost_reply_before_replacement` against durable operation state, current `BoundaryPolicy`, effective `ScopedDispositionRecord`, and fresh independent target observations. On `ScopedInvestigationRequired` (duplicate/conflicting effects), halt retries and inspect target state; on `UnresolvedPendingReconciliation`, obtain a complete fresh observation rather than retrying automatically. Use `correlate_helper_revision_fanout` to contain only tasks with proven dependency on a defective helper revision (`#2737`) while keeping corrected-helper and sibling scopes operable, and `recover_for_cold_recipient` to resume eligible tasks without originating chat history.
- **Targeted verification**: Run `cargo test --locked --test scoped_containment_2880` to verify `#2880` (dispositions, layer separation, lost-reply reconciliation, helper fan-out correlation, cold recovery).

## Operating Formal Factory Verification & Recovery (#2661, #2589, #2588, #2578, #2868)

- **Offline Ring-0 verification suites**: Run targeted kernel checks with zero external daemons, schedulers, or model judges:
  - `#2661` intent alignment & legacy schema compatibility: `cargo test --locked --lib core::trajectory::tests::issue_2661_`
  - `#2589` stagnation hints, 1,296-state transition matrix, deadline races & durable traces: `cargo test --locked --test obligation_ledger_tests` and `cargo test --locked --lib core::governed_transition::tests::issue_2589_`
  - `#2588` effect-boundary 2×2 scope freeze: `cargo test --locked --lib core::trajectory::execution::tests::issue_2588_`
  - `#2578` verifier independence qualification: `cargo test --locked --lib core::governed_transition::tests::issue_2578_`
  - `#2868` sidecar verification history lookups & byte-identical governance documents: `cargo test --locked --lib core::validation_history::tests::issue_2868_`
- **Operational recovery semantics**:
  - When `record_transition_durable` returns `TransitionRecordOutcome::ReconciliationPending`, withhold completion claims and reconcile durable trace state before retrying.
  - When `evaluate_effect_boundary` returns `EffectBoundaryAction::RequireReadbackBeforeRetry` or `PendingAttempt::can_retry()` is `false` after a late or conflicting effect, perform explicit state readback backed by a valid evidence digest (`PendingAttempt::record_readback_confirmed(&mut self, readback_evidence_hash)`) before dispatching any retry.
  - When `lookup_for_target`, `lookup_current_workunit`, or `evaluate_target_verification_status` reports `VALIDATION_HISTORY_UNAVAILABLE` / `TargetVerificationStatus::Unavailable` (unreachable/corrupt sidecar ref, tampered digest, invalid SHA, or unsupported cloud backend), treat status as unavailable rather than missing or demonstrated test failure, and restore authentic sidecar history before re-querying.
  - Legacy `1.0.0` and `1.1.0` trajectory artifacts remain readable and hash-verifiable without migration rewrites; writing, mutating, or 3-way-merging intent changes onto a trajectory via `write_trajectory`, `append_instruction`, or `merge_trajectory_section` upgrades it to `1.2.0` (`TrajectoryVerdict::Unassessed` until revision-bound independent criterion assessments covering non-empty `required_obligations` are recorded).
  - Note: Standalone Ring-0 kernel evaluators (`evaluate_effect_boundary`, `decide_governed_transition`, `PendingAttempt`, `qualify_claim_independence`, `evaluate_target_verification_status`) are invoked via Rust library APIs and tests in this change; CLI/harness orchestration wiring is follow-up scope.

## Two-Step Release Workflow Rollout Playbook (#2642, #2849, #2879)

- **Activated live checks (`#2642`, `#2849`)**:
  - `Workspace lifecycle (actual Docker)` in `.github/workflows/ci.yml` now runs with `timeout-minutes: 25`.
  - Every `build-local-artifacts` target in `.github/workflows/release.yml` now runs `assets/tools/verify_release_cli_parity.sh` before uploading artifacts.
- **Step-1 -> Step-2 rollout boundary for `#2879` (draft-gated GitHub Releases)**:
  - **Step 1 (this change):** Controller admits `DRAFT_GATED_RELEASE_WORKFLOW_DIGEST` (`tests/fixtures/release-draft-gated-2879.yml`), while `.github/release.toml` remains unchanged (no `git_release_draft = true` yet) so intermediate `release-plz` releases are never stranded in draft before `.github/workflows/release.yml` can un-draft them.
  - **Step 2 (atomic follow-up after controller release):** In ONE commit, set `git_release_draft = true` in `.github/release.toml`, copy `tests/fixtures/release-draft-gated-2879.yml` byte-for-byte into `.github/workflows/release.yml`, and refresh `[proof.required_profile].reviewed_sources_digest` in `.decapod/config.toml`.
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`

### Bazel Rust tools on macOS

`.config/build/bazelrc` enables the macOS configuration automatically. That configuration keeps debug sections in Rust tools compiled for Bazel execution so the dynamic loader can open procedural macro libraries despite the Mach-O alignment bug in the pinned toolchain. The application target retains its existing compiler settings and Bazel still runs actions in its sandbox.

## Cloud service transition and recovery operations (#2163)

During temporary Cloud unavailability or maintenance windows (`503` / `429`
with `Retry-After` or `Decapod-Cloud-Status: maintenance`), operators and
agents keep the committed `backend = "cloud"` repository configuration and
existing valid sessions without re-enrolling, re-selecting projects, or falling
back to local SQLite. Read-only operations automatically perform bounded
jittered retries capped by `ReadRetryPolicy::bounded()` and clamped
`Retry-After` ceilings (`<= 3600s`). Mutating operations that lose
acknowledgements after dispatch surface `unknown_mutation_outcome` with
`readback_required: true` and stable request/operation identities so operators
reconcile through authoritative Cloud readback (`docs/book/src/reference/cloud-todo-recovery.md`).

## Review Linux setup build input changes

When the Linux Bazel setup target changes, review and record the new complete source inventory under `proof.required_profile.reviewed_sources_digest`. Verify the exact setup artifact through native publication and check that its executable fits the existing member limit. An oversized-member refusal names the archive member and its declared count in bytes so the producer can be corrected.

## Targeted initialization of existing agent entrypoints

Use a targeted init option to select the active agent entrypoints that Decapod adopts. Targeting a secondary entrypoint also selects the shared AGENTS.md contract. Only selected authored files are backed up and regenerated. Unselected entrypoints remain active with their original content. Use --all to adopt all supported entrypoints.

### Continuation for automatic workspace reclamation

Ordinary client calls resume the bounded scan after the last candidate it
reached, across owned build scratch and managed workspace entries. The
project collector lease serializes apply passes, and the maintenance state
stores an atomic position for the next call. Each candidate still needs
current ownership, custody, identity, and Git evidence before reclamation.
An unreadable lifecycle inventory aborts the pass before any candidate is
evaluated or removed.

### Standalone Git uniqueness

A standalone clone owns its Git references and reflogs. The collector
checks all of its reference namespaces, including annotations and custom
references. It checks the clone's reflogs for commits outside accepted
and verified integrated history. A linked checkout contributes its own
HEAD reflog. Unreadable or incomplete history preserves the workspace.

### Default workspace host reserve

When committed workspace policy omits its disk floor, admission reserves
five percent of the workspace filesystem, with a 512 MiB minimum and a
32 GiB maximum. Admission checks available bytes on the destination and
gives the bounded collector one opportunity under pressure. The reserve
automatically scales with the volume. An explicit committed disk floor,
including zero, continues to control the allocation.

### Integration evidence for historical standalone workspaces

The existing collector verifies an authenticated merged pull request against
its local accepted base. When the source and integration commits are in
separate Git object stores, the clone's fork must be an ancestor of both
the checkout and the authenticated integration. For a squash or rebase,
each changed path must match the integration tree by type, mode, and
object ID. Reclamation also requires ownership, current custody,
quiescence, and a clean checkout.

## Operating autonomous repository contract transitions and dual-root verification (#2294, #1949)

- **Zero ceremonial prompts in validation:** `decapod validate` adjudicates `repo.pr-readiness.v1` transitions deterministically without launching loopback WebAuthn listeners or pausing for Touch ID, passkey, or manual maintainer approval ceremonies.
- **Dual-root diagnostics:** When Layer B triggers `DualRootRequired`, Pass 1 writes private diagnostics to `<evidence_dir>/dual-root-base-{N}.{stdout,stderr,diagnostic.json}` recording `accepted_base_sha`, `overlaid_paths`, `overlay_package_json_scripts`, exit code, and termination before Pass 2 executes `native-{N}` checks.
- **Autonomous remediation loop:** On `ACCEPTED_REPOSITORY_CONTRACT_CHANGED`, `PROOF_PROFILE_RECONCILIATION_REQUIRED`, `STALE_COMMAND_CONTRACT`, or `ACCEPTED_BASE_VERIFIER_FAILED`, agents reconcile digests, restore weakened obligations, or fix candidate code failing the accepted-base verifier, checkpoint, and rerun `decapod validate`.

### Rust validation worker scratch custody

A Rust worker binds its actual target directory to a fresh ownership
record when the authoritative lifecycle store is available. The finished
worker marks that generation eligible. The ordinary workspace collector
verifies identity, removes the owned compiler output, and records the
cleanup receipt. A worker with no initialized store uses fresh temporary
storage scoped to the invocation.
### Standalone index recovery during retirement

The collector may retire an owned standalone clone with a staged-delete
and untracked overlap when it can verify the exact integrated checkout.
All deleted paths must have the same on-disk files, modes and Git objects
as the verified commit, and all other tracked files must also match.
It checks that there is no active local process or unfinished Git
operation, retains the original index in private proof storage, and
binds its digest into the reclaim receipt. An ambiguous or unverified
checkout remains available for recovery.

Reclamation depends on Git reading the selected checkout's own repository
and index. Inherited Git overrides preserve all resources until collection
can inspect the checkout directly.

### Long-validation session renewal and post-expiry recovery (#2083)

- Operators and agents running long validations or concurrent Local worktrees inspect `usable_horizon` (`decapod workspace diagnose --json`, `decapod todo claim`, `decapod todo renew --heartbeat`) and run `decapod session renew` before expiry to extend checkout session TTL without rotating task `lease_generation` or `revision`.
- `src/decapod/lib.rs::verify_local_session_before_archive` rechecks checkout session authority and triggers scoped `cleanup_expired_sessions` before `core::validation_history::finish_archive` can persist a completion record. If a checkout session expires or is revoked mid-validation, archival refuses with `VALIDATION_HISTORY_PERSIST_FAILED` / `TASK_LEASE_EXPIRED_OR_RELEASED` while preserving `proof_ready`, worktree commits, and active peer-worktree claims.
- Recovery after session expiry follows the documented path in `docs/agent/error-recovery.md`: re-establish the session (`decapod session acquire`), reclaim task custody (`decapod todo claim --id <task-id>`), and revalidate the exact candidate commit and accepted base under current custody before publication.

### Recovering an association after a standalone branch rename (#2034)

When an owned standalone checkout has no matching merged pull request by branch name, `core::workspace_gc::verify_merge_checked` asks `PrMergeProvider::lookup_pr_by_head` (`GitHubCliMergeProvider::lookup_pr_by_head`) for pull requests associated with the exact local commit via `repos/{repo}/commits/{head_oid}/pulls?per_page=100`. The head and base repositories must match the same canonical repository ID and slug, the page must be non-truncated (`< 100`) and unambiguous, and the protected base must contain an accepted merge commit whose exact Git ancestry contains the local head (`pr_exact_head_ancestry_required` fails closed otherwise). Unintegrated checkouts report explicit `head_not_integrated` skip reasons, and `run_gc_with_providers` preserves any checkout whose ledger owner `task_id` or `workstream_id` references an active claimed task even when the task ID does not appear in the checkout path or branch name.

### Stock macOS Bash 3.2 source-CI carrier Step-1 admission (#2314)

- `src/decapod/core/readiness_profile.rs::required_source_catalog_for_provider` admits the path-bound reviewed next-hop GitHub Actions carrier digest `sha256:d74a1f059af3e76cd69ab98b1aa45e00edec45162811df63c663797d2ab57c5b` strictly for `.github/actions/source-ci-profile/action.yml` under `Provider::GithubActions` (corresponding to reviewed commit `d78561dde`, which replaces the bare `[[ ... ]]` check with an explicit `if ! [[ ... ]]; then ... exit 1; fi` rejection path so all 60 `source_ci_profile_policy` tests pass on both stock macOS Bash 3.2 and Homebrew Bash 5).
- Unregistered paths and non-reviewed carrier bytes continue to fail closed with `ControllerContractUnsupported`; live activation of `.github/actions/source-ci-profile/action.yml` follows in Step 2 after this controller prerequisite is released.

### Attempt-scoped integration artifacts and bounded dependency-download retries Step-1 admission (#2064, #2071)

- `assets/tools/source_ci_profile.rs::ATTEMPT_SCOPED_WORKFLOW_DIGEST` (`sha256:2ea16ad0e9855497271c9ab589e72d785d2586986140d2c022faf268b77ae403`) and `src/decapod/core/readiness_profile.rs::reviewed_next_hop_workflow_digests` admit the reviewed next-hop `.github/workflows/ci.yml` combining bounded retries for pinned dependency downloads (`#2064`) and 17 attempt-scoped integration artifact names (`#2071`) while keeping `ConsumerProof::Separate` and the full required check plan intact.
- Unreviewed `.github/workflows/ci.yml` edits and non-matching paths continue to fail closed with `ControllerContractUnsupported`; live workflow activation follows in Step 2 after this controller prerequisite is released.

## Native AMD64 & ARM64 GHCR Release Container Builds — Controller Prerequisite (#2258)

- **Two-step readiness rollout**: To eliminate multi-hour QEMU `linux/arm64` emulation on GHCR container releases (`v0.179.0` Debian/glibc `1h 28m 41s`, Alpine/musl `2h 22m 18s`), `src/decapod/core/readiness_profile.rs::validate_release_workflow_pair` now admits the reviewed Step-1 successor `.github/workflows/release-images.yml` digest `NATIVE_RELEASE_IMAGES_WORKFLOW_DIGEST` (`sha256:b131a41bc7fe9a7a7526001686f3e6567175d08b48e8f02c30819c008cb5fc4d`) alongside the existing split `RELEASE_IMAGES_WORKFLOW_DIGEST`, strictly coupled to `SPLIT_RELEASE_WORKFLOW_DIGEST`.
- **Reviewed native image contract**: The admitted successor workflow builds `linux/amd64` natively on `ubuntu-latest` and `linux/arm64` natively on `ubuntu-24.04-arm` (zero QEMU emulation), publishes each platform image by digest (`push-by-digest=true`), assembles the existing `<tag>-debian` (glibc, `rust:1.96.1-slim-bookworm` / `debian:bookworm-slim`) and `<tag>-alpine` (musl, `rust:1.96.1-alpine` / `alpine:3.20`) multi-arch OCI indexes via `docker buildx imagetools create`, and verifies anonymous GHCR pull plus both `linux/amd64` and `linux/arm64` manifest entries. PR-readiness obligations, exclusions, and unreviewed-workflow rejection remain unchanged (`src/decapod/core/readiness_profile/tests.rs`).

## GNU Linux libc Compatibility Floor Declaration & Verification (#2159)

- **Declared GNU Linux compatibility floor**: `src/decapod/core/gnu_libc_floor.rs` declares `DEBIAN_12_GLIBC_FLOOR` (`GLIBC_2.36`, concrete runtime image `debian:bookworm-slim` / Debian 12 `bookworm`) for both released GNU Linux targets (`x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`). `extract_glibc_symbol_versions` and `verify_glibc_floor` / `verify_symbol_table_output` fail closed on unknown targets, missing dynamic `GLIBC_*` symbols, malformed version tokens, or any symbol exceeding `GLIBC_2.36` (preventing host-libc drift such as Ubuntu 24.04 `GLIBC_2.39` archives from breaking Debian 12 native proof environments).
- **Older-distribution supported alternative**: Hosts carrying a glibc older than `2.36` use the checksum-verified musl container image (`ghcr.io/decapodlabs/decapod:<version>-alpine`) or build natively from the checksum-verified published crates.io release crate on the target host (`GnuLinuxTargetFloor::older_distribution_fallback`).
- **Step-1 release workflow admission**: `src/decapod/core/readiness_profile.rs` admits the reviewed successor `.github/workflows/release.yml` digest `GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST` (`sha256:af89876056c5c528668d21d5db0f60cabd270aeb0a60c928f2ea3200e2eed5e0`) — which pins GNU Linux artifact builds to `ubuntu-22.04` (glibc 2.35), enforces `readelf -Ws` max `GLIBC_* <= GLIBC_2.36`, and boots the extracted archive inside `debian:bookworm-slim` prior to upload — while preserving split `release-images.yml` coupling and PR readiness obligations.

Hosted retirement requires one Propodus record for the current project, task,
workspace, custody identifier and fencing generation. An unreadable machine
custody file preserves its checkout without a hosted retirement request. A
release for an older generation cannot authorize deletion of the current one.

Managed supplemental Rust workers read `workspace.min_free_bytes` from the
accepted Git revision. If it is unspecified, the host reserve is 5% of each
volume's capacity, with a 512 MiB minimum and 32 GiB maximum. The controller
checks the proof and owned Cargo target volumes before launch and while the
native worker runs. An exhausted reserve stops the owned process group and
reports the measured free bytes, required reserve and affected path. This
supervision applies to supplemental workers started by validation.

### Concurrent workspace admission

New linked and standalone workspaces use the same repository admission
lease from the committed capacity check through completed checkout
allocation. If another process holds the lease, the new allocation
returns `WORKSPACE_ADMISSION_BUSY` and can retry. Existing registered
checkouts can still be reused. Runtime startup and compilation occur
after the allocation lease is released.

### Step-2 CI and Release Workflow Activations (#2073, #2080, #2241, #2258) & Wave-2 Admissions (#2159, #2314, #2064, #2071)

- **Activated under released `v0.193.0` controller admission:**
  - `.github/workflows/docs_autosync.yml` (`#2073`): switched to report-only governed drift projection (`DOCS_AUTOSYNC_REPORT_ONLY: 'true'`) with `contents: read` / `pull-requests: read` and artifact upload (`docs-autosync-drift-report-*`), preventing scheduled PR-creation denial failures.
  - `.github/workflows/constitution-sync.yml` (`#2080`): verifies release-branch replacement push parents against accepted `origin/master` before schema validation.
  - `.github/actions/source-ci-profile/action.yml` (`#2241`): bounded 3-attempt Rustup transient download/checksum retry with fallback bootstrap via `dtolnay/rust-toolchain@master`.
  - `.github/workflows/release-images.yml` (`#2258`): builds `linux/amd64` natively on `ubuntu-latest` and `linux/arm64` natively on `ubuntu-24.04-arm` (`build-decapod-image`), pushes per-platform digests without QEMU, and assembles `-debian` and `-alpine` multi-arch OCI indexes via `docker buildx imagetools create` (`merge-decapod-image`) with anonymous GHCR pull verification.
- **Activated under released `v0.193.1` controller admission (Step-2 Wave 2):**
  - `.github/workflows/release.yml` (`#2159`, `GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V2` `sha256:58fc4e99…`): pins GNU Linux `cargo-dist` artifact runners (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`) to `ubuntu-22.04` and runs a post-build `readelf -Ws` + `debian:bookworm-slim` container smoke check (`"$bin" --help >/dev/null` and `"$bin" capabilities --format json >/dev/null`) enforcing the declared `GLIBC_2.36` / Debian 12 floor (`tests/release_workflow_policy.rs::release_workflow_pins_gnu_linux_glibc_floor_and_debian12_smoke_test`).
  - `.github/actions/source-ci-profile/action.yml` (`#2314`, combined `#2241` + `#2314` carrier digest `sha256:122c3553…`): wraps the immutable commit-ID regex check in `if ! [[ "$base" =~ ... ]]; then ... exit 1; fi` so stock macOS Bash 3.2 handles non-commit base inputs cleanly on top of the active Rustup retry step (`tests/source_ci_profile_policy.rs::provider_carrier_selects_only_immutable_opted_in_executor_and_keeps_legacy_rollout`).
  - `.github/workflows/ci.yml` (`#2064`, `#2071`, `ATTEMPT_SCOPED_WORKFLOW_DIGEST_V2` `sha256:22151b16…`): passes `--retry-all-errors` on pinned `cargo-machete` / `cargo-deny` downloads and scopes all 17 integration bootstrap, custody verifier, Linux test archive, and per-shard receipt artifacts with `-attempt-${{ github.run_attempt }}` (`tests/source_ci_profile_policy.rs`, `tests/integration_custody_policy.rs`), reconciling `.decapod/config.toml` `reviewed_sources_digest` to `sha256:5aaface1…`.
- **Activated under released `v0.193.3` controller admission (Step-2 V3):**
  - `.github/workflows/release.yml` (`#2159`, `GLIBC_FLOOR_RELEASE_WORKFLOW_DIGEST_V3` `sha256:d3de67e9…`): registers `docker/setup-qemu-action@v3` (`platforms: arm64`) on `ubuntu-22.04` before running the `linux/arm64` `debian:bookworm-slim` smoke test (`tests/release_workflow_policy.rs`, `tests/fixtures/release_pinned_preparation.yml`), reconciling `.decapod/config.toml` `reviewed_sources_digest` to `sha256:12b82474…`.

### Horizon-1 Operational Behavior: Remote Readback Diagnostics, Discovery Budgets, and Intake Sync Policy (#2445, #2458, #2464)

- **Remote `observe.*` readback diagnostics (`#2445`)**: In Cloud-configured checkouts without an active read-only remote session, `observe.*` projections return explicit `CLOUD_DATASTORE_READBACK_UNAVAILABLE` diagnostics with `implicit_fallback_occurred = false` rather than hanging on interactive login or silently reading local `.decapod/data/decapod.db`. Operators remediate missing remote schema columns by applying the remote `tasks` parity migration (`ref`, `component`, `depends_on`, `blocks`, `intent_anchor`) before retrying writes or reads.
- **Bounded `decapod discover` resource limits (`#2458`)**: Discovery runs daemonless with per-command Git timeouts (`12s`), default caps (`max_files = 50_000`, `max_content_files = 1_024`, `max_content_bytes = 8 MiB`, `64 KiB` per blob), prioritized manifest/template blob reads before general CBOM source scans, and explicit `bounds.truncated` / `bounds.truncation_reasons` reporting so large monorepos remain deterministic and bounded without mutating working trees or Git locks (`GIT_OPTIONAL_LOCKS=0`).
- **Intent intake operational boundary (`#2464`)**: `sync_policy = "intake_only"` (default) binds external URIs on task creation without emitting status projections; `sync_policy = "mirror_verified_status"` enables read-only `decapod.intent.proof-projection.v1` generation from verified proof receipts for operator/pipeline consumption while keeping outbound forge mutations outside the Decapod kernel.

### Hosted macOS Unacquired-Runner Capacity Recovery Operations (#2069)
- **Automatic bounded recovery during `decapod validate`**: When a GitHub Actions preflight workflow finishes with `conclusion` in `{failure, cancelled}` and every non-success, non-skipped job in that attempt is an unacquired hosted-runner cancellation (`runner_id == 0`/absent, empty `runner_name`, `0` executed steps, non-`self-hosted` — e.g., `Golden Vectors (macos-latest)` during macOS arm64 capacity constraints), `decapod validate` rechecks cancellation/deadline, `accepted_base`, and remote candidate binding, waits bounded exponential backoff (`15s -> 30s -> 60s`, default max `3` automatic retries), and triggers a sealed exact-run `POST /actions/runs/{run_id}/rerun` so all attempt-scoped source-CI custody artifacts remain bound to one attempt (`#2071`).
- **Fail-closed operational boundaries**: Any genuine test/build failure, acquired job cancellation (`runner_id != 0`, non-empty `runner_name`, or `steps.len() > 0`), mixed failure combining an unacquired job with a real failure, remote `accepted_base` movement (`STALE_ACCEPTED_BASE`), or `gh` rerun permission denial stops immediately with zero further retries. Exhausting the bounded retry budget emits `HOSTED_RUNNER_CAPACITY_EXHAUSTED`, preserves `github-runner-capacity-retries.json` in the evidence directory with recorded job IDs and queue durations, and keeps `publication_ready = false` until a subsequent exact-candidate attempt actually acquires a macOS runner and passes all required checks.
- **Repository policy opt-out**: Repositories using `.decapod/EXTERNAL_ACTIONS.json` can explicitly disable automatic workflow reruns by configuring `{"capability": "preflight_retry", "allowed_bins": []}`. Live hosted-runner recovery behavior beyond deterministic unit/host-fixture suites is observed whenever GitHub Actions exercises the released controller binary during a real macOS capacity event.
### CI `musl-publication` 40-Minute Timeout — Step-1 Admission & Step-2 Activation (`#2487`)
- **Observed operational bottleneck**: Following `v0.194.0` compile-time growth, `.github/workflows/ci.yml` job `musl-publication` (`timeout-minutes: 20` on `ubuntu-latest`) regularly hit the 20-minute ceiling during `Run musl no-replace publication regressions` after ~6m 45s in `Compile the release CLI for musl`, canceling green runs and blocking attempt-scoped custody collection.
- **Step-1 controller admission (`src/decapod/core/readiness_profile.rs`, `tests/fixtures/ci_musl_timeout_2487.patch`)**: Admits `MUSL_TIMEOUT_WORKFLOW_DIGEST` (`sha256:35d8a88dd14c6afeb76c58421a43e4be7fb1c96b16cba2cf25b51399fdaa86d6`) strictly for `.github/workflows/ci.yml` in `reviewed_next_hop_workflow_digests()` and `SourceInventory::consumer_proof()`, verified by `src/decapod/core/readiness_profile/tests.rs::musl_timeout_workflow_admits_only_the_reviewed_patch_and_preserves_checks` and `tests/source_ci_profile_policy.rs`.
- **Step-2 activation (live under `v0.196.0`)**: Applied `tests/fixtures/ci_musl_timeout_2487.patch` to `.github/workflows/ci.yml` raising `musl-publication` `timeout-minutes` from `20` to `40` (`sha256:35d8a88dd14c6afeb76c58421a43e4be7fb1c96b16cba2cf25b51399fdaa86d6`) and reconciled `.decapod/config.toml` `proof.required_profile.reviewed_sources_digest` (`sha256:521f5846f263ab73eda76498b58d4c48ad06838035a2a7d31f2df9619435bf83`) without altering any required checks, matrices, triggers, or custody uploads.

## Retired Deploy Docs Migration & Controller Bootstrap Path (#2653, #2654)
- **Reviewed digest transition (`src/decapod/core/readiness_profile.rs`):** Updates `.github/workflows/docs_sync.yml` to its reviewed digest (`sha256:152e9686c844bcf5c09a37c82b2b0a4baf645dd7f8594c0690dc20908407c2e9`) while retaining the prior `docs_sync.yml` digest (`sha256:c3953bd209b16656640984051555c61941a210fb7d9549419e79c6cd1a7f05fe`) in `reviewed_next_hop_workflow_digests()`.
- **Bootstrap sequence for existing installed controllers:** Controllers cut before this change read `origin/master`'s prior `source_ci_profile.rs` referencing retired `docs.yml`. Once this PR merges to `master` and a new Decapod release is cut, installed controllers upgraded via `decapod session acquire` automatically require `docs-build` from active `docs_sync.yml` without reactivating retired `docs.yml`.

## Research Publication Admission, Author Review & Offline Package Verification (#2856, #2857)
- **Human-gated external publication workflow (`docs/research/authority-independence/AUTHOR_REVIEW_PACKAGE.md`):** Manuscripts staged under `docs/research/` remain in `DRAFT_PENDING_AUTHOR_REVIEW` until explicit human author sign-off completes formal/provenance audit review and selective-disclosure verification. Automated external submission to alphaXiv, `DecapodLabs/research`, `omnigent-ai/omnigent#19237`, or `openai/codex#65305` is prohibited.
- **Deterministic local package check (`python3 docs/research/verify_research_packages.py`):** Operators and reviewers verify manifest JSON integrity, compiled PDF header/SHA-256 parity (`tectonic 0.17.0` build of `Authority_Is_Not_Intelligence.pdf`), committed conformance receipt digests, absence of superseded duplicate directories, and public-safety filters offline before committing or depositing research packages into `https://github.com/DecapodLabs/research`.
- **OpenResearch telemetry & workspace hygiene:** When using `orx` alongside confidential research repositories, operators disable opt-out analytics and feedback via `orx telemetry off` and preserve `alexhraber/OpenResearch` as an untouched upstream fork separate from institutional research corpora.

<!-- decapod:capability-overlay:background-processing:start -->

Generated capability obligations: `background-processing` is declared for this project. These are decisions and proof requirements, not claims of implemented behavior. Resolve each against project source and tests; record unsupported or non-applicable mechanisms explicitly.

## Background Processing Operations Overlay

### Queue Visibility
- Queue depth, processing rate, and latency MUST be monitored
- If a dead-letter queue exists, define visibility and alerting obligations for it
- Worker health and processing rate metrics required

### Shutdown Behavior
- Graceful shutdown: stop accepting new work, finish current job
- Drain behavior and timeout MUST be selected for the deployment
- Termination and requeue behavior MUST be selected and proven for the deployment

### Worker Health
- Worker liveness and readiness probes
- Queue depth alerts for backpressure detection
- Processing latency percentiles (p50, p95, p99)
<!-- decapod:capability-overlay:background-processing:end -->

<!-- decapod:capability-overlay:persistent-state:start -->

Generated capability obligations: `persistent-state` is declared for this project. These are decisions and proof requirements, not claims of implemented behavior. Resolve each against project source and tests; record unsupported or non-applicable mechanisms explicitly.

## Persistent State Operations Overlay

### Backup & Recovery
- Backup scope, schedule, retention, and restore evidence MUST be selected for the project
- Recovery point objectives MUST be explicit project decisions, not assumed values
- Recovery time objectives MUST be explicit project decisions, not assumed values
- Restore verification cadence MUST be recorded with the operational proof plan

### Migration Operations
- All schema changes via migration files
- Migration rollback procedures documented
- Migration downtime and availability effects MUST be declared; zero downtime requires project-specific proof
- Migration health checks and rollback triggers
<!-- decapod:capability-overlay:persistent-state:end -->

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- Operational/deployment/workflow surfaces (15): `.github/workflows/cascade-upgrade.yml`, `.github/workflows/ci.yml`, `.github/workflows/constitution-sync.yml`, `.github/workflows/decapod-validate.yml`, `.github/workflows/docs.yml`, `.github/workflows/docs_autosync.yml`, `.github/workflows/docs_sync.yml`, `.github/workflows/emit-release-cascade.yml`, `.github/workflows/nix-flake.yml`, `.github/workflows/release-images.yml`, `.github/workflows/release.yml`, `.github/workflows/security-audit.yml`, `flake.nix`, `src/decapod/plugins/container/Dockerfile.template`, `tests/unit/lib_generated_dockerfile_heal_tests.rs`
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `bccf7876af79206f9d0d2e76e1c3e363b8906b8793e7044aa377be721ede0325`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (14 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (44 files), `bindings/` (9 files), `docs/` (4 files), `examples/` (1 files), `packages/` (4 files), `src/` (389 files), `tests/` (407 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->
