## Operating Dual-Root Pass 1 Base-Parity Diagnostics (#2915)

- **Distinguishing broken accepted bases from candidate regressions (`#2915`)**:
  1. When `decapod validate` fails during Dual-Root Pass 1, inspect the reported blocker code:
     - `ACCEPTED_BASE_VERIFIER_FAILED`: the accepted base verifier passed on `accepted_base_sha` (or parity was inconclusive), so treat the failure as a candidate regression or unapproved verifier-contract break.
     - `BASE_VERIFIER_BROKEN_ON_ACCEPTED_BASE`: the exact same verifier also fails on unmodified `accepted_base_sha` (for example, a wall-clock-expired test fixture on the base branch). Readiness remains fail-closed (`publication_ready = false`); land the fix on the accepted base branch first (or use an owner-authorized contract transition) and merge the repaired base into the work branch before re-running `decapod validate`.
  2. Verify classifier behavior with `cargo test --locked --test dual_root_broken_base_2915`.

## Operating Plane 4 Sidecar Witness Repair (#2904)

- **Sanctioned dry-run and quarantine-reinit workflow (`#2904`)**:
  1. When a workspace or RPC command fails with a Plane 4 `witnesses.db` `Corrupt` open error, follow the surfaced hint and run `decapod state repair-witnesses --dry-run --format json` to inspect `.local/witnesses.db` read-only and preview `planned_quarantine_path` (`.local/witnesses.db.corrupt.<utc-ts>`) without touching disk.
  2. Run `decapod state repair-witnesses --format json` to atomically move the corrupt `witnesses.db` (and any `-wal`/`-shm`/`-journal` sidecars) to `.local/witnesses.db.corrupt.<utc-ts>` preserving forensic bytes and reinitialize a clean `DELETE`-mode Plane 4 schema while leaving Plane 2/3 Git-native sidecar refs and legacy `.decapod/data/` untouched.
  3. On healthy or absent witness stores, `decapod state repair-witnesses` exits cleanly as a zero-mutation no-op (`status: "healthy"` or `"absent"`).
  4. Verify with `cargo test --locked --test state_repair_witnesses_2904` and `decapod state status --format json`.

## Fast Post-Upgrade Projection Refresh (#2945), Remote-Only Disk Headroom (#2946) & CLI Triage (#2947)

- **Resolving `RELEASE_PROJECTION_DRIFT` after a Decapod upgrade (`#2945`)**: Run `decapod rpc --op specs.refresh` with the target Decapod release to refresh both `.decapod/managed/.manifest.json` and an existing `.decapod/managed/Dockerfile.decapod` in one fast call before recording canonical `review-spec` entries and checkpointing.
- **Remote-only CI validation on space-constrained workstations (`#2946`)**: Repositories whose committed base configures strictly remote GitHub Actions or Buildkite preflights (no local `[proof].commands`, `repository_contract`, or `rust_workers`) and omits `[workspace].min_free_bytes` use a bounded 4 GiB remote-preflight default reserve during `decapod validate`, while local-proof repositories and explicit committed `min_free_bytes` floors keep their full reserves.
- **Canonical spec reviews & publication-material checkpoint verification (`#2947`)**: Run `decapod govern plan review-spec --help` for the 4 accepted canonical spec paths, and pass immutable commit SHAs (`$(git rev-parse <base>)` / `$(git rev-parse HEAD)`) when invoking `decapod govern artifacts verify-checkpoints --publication-material`.

## Operating Remote Tag Sync (#2582), Multi-Workstream Consolidation (#2830) & Shared-Host Validation Slots (#2948)

- **Recovering from `REMOTE_TAGS_UNFETCHED` during `decapod validate` (`#2582`)**:
  - When a newly published release tag on `origin` has not been fetched locally, `decapod validate` fails closed with `SNAPSHOT_UPLOAD_INCOMPLETE: REMOTE_TAGS_UNFETCHED: ...` naming the missing tag(s) and prints deduplicated `REQUIRED_PROOF_NOT_AUTHENTICATED (xN checks; ...)` text summaries. Run `git fetch origin --tags` and rerun `decapod validate`. If `local unpublished tag(s)` or `mismatched object IDs` are reported instead, remove or reconcile the unauthorized local tag before retrying.
- **Consolidating two independently proven workstreams into one PR (`#2830`)**:
  1. Ensure both parent branches have complete, passing `verify-checkpoints` histories against accepted `origin/<target_base>`.
  2. On the primary workstream branch, run `git merge --no-commit --no-ff <absorbed-branch>` and resolve any source/spec conflicts while preserving all accepted-base `

## ` Living Specs headings.
  3. Run `decapod govern artifacts reconcile-merge --consolidate-workstreams --primary <primary-change-id> --absorbed <absorbed-change-id> --reason "<maintainer justification>"` to merge claims/policy/obligations and record the `WorkstreamConsolidation` audit entry under primary custody.
  4. Record a fresh checkpoint (`decapod govern artifacts checkpoint`), stage `.decapod/governance.json`, commit the merge, verify with `decapod govern artifacts verify-checkpoints --base-branch <accepted-base-sha> --head-ref HEAD --target-base <target>`, and run `decapod validate`.
- **Running remote-CI `decapod validate` alongside local validations (`#2948`)**:
  - On remote-CI repositories (`validation_github_actions_preflights = true` or `validation_buildkite_preflights = true`), `decapod validate --wait-for-slot` acquires a host-local compute slot only for fast local preflight (`cargo fmt` / structural gates) and releases it immediately before entering GitHub Actions / Buildkite polling, preventing 15–60 minute cross-repo slot starvation and eliminating false ambient-load contention notices on unrelated local repositories.

## Operating Long Remote-CI Validations (#2907) & Merge Living Specs Audits (#2909)

- **Long-running GitHub Actions / Buildkite validation waits (`#2907`)**:
  - During `decapod validate` remote preflights (60–80+ minutes), the synchronous poll loop automatically renews the active task's own heartbeat lease every 5 minutes without spawning background processes (`INV-DAEMONLESS`) and without rotating `lease_generation` or invalidating `ValidationBinding`.
  - If validation aborts mid-poll with `TASK_LIFECYCLE_CUSTODY_CHANGED`, another actor legitimately took over, superseded, or released the task lease; inspect `decapod todo status` / `decapod todo list` before reclaiming or re-validating rather than forcing renewal.
- **Resolving `SPEC_HEADING_REGRESSION` during `decapod govern artifacts reconcile-merge` (`#2909`)**:
  - When multi-branch `git merge --no-ff` conflict resolution accidentally removes one or more accepted-base `

## ` headings in `.decapod/managed/specs/*.md`, `decapod govern artifacts reconcile-merge` fails closed before writing `.decapod/governance.json` and lists each affected spec file and dropped heading.
  - Restore the missing `

## ` section(s) from the accepted base commit (`git show <base>:.decapod/managed/specs/<FILE>.md`) and re-run `decapod govern artifacts reconcile-merge`. Only pass `--allow-dropped-spec-headings` when a top-level section removal is explicitly intentional; the CLI emits a structured warning to `stderr` while outputting the reconciled JSON document to `stdout`.

## Operating Container/VirtioFS Checkout Observation Timeouts (#2908)

- **Triaging `AUTHORING_CHECKOUT_UNVERIFIED: TIMEOUT_UNDER_LOAD` on containerized VirtioFS mounts**:
  1. Reclaim stale clean merged worktrees so `git worktree list --porcelain -z` stays fast: run `decapod workspace prune-merged --dry-run` followed by `decapod workspace prune-merged`.
  2. Serialize concurrent host validations with `decapod validate --wait-for-slot` (or `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS=1`).
  3. Inside containers, `observe_checkout()` automatically defaults to `45s` (vs `15s` native host); under sustained VirtioFS contention, operators may raise `DECAPOD_OBSERVE_CHECKOUT_TIMEOUT_SECS` up to `180` seconds (`[15, 180]s`, bounded by `INV-BOUNDED-VALIDATE`). Timeouts always remain fail-closed and never admit an unverified checkout.

## Two-Step Release Workflow Rollout Playbook (#2642, #2849, #2879, #2910)

## Release publication and recovery (#2642, #2849, #2879)

- **Activated live checks (`#2642`, `#2849`, `#2910`)**:
  - `Workspace lifecycle (actual Docker)` in `.github/workflows/ci.yml` now runs with `timeout-minutes: 25`.
  - Every `build-local-artifacts` target in `.github/workflows/release.yml` now runs `assets/tools/verify_release_cli_parity.sh` before uploading artifacts.
  - When `--docker-image` is supplied (`x86_64-unknown-linux-gnu` / `aarch64-unknown-linux-gnu` release probes), `assets/tools/verify_release_cli_parity.sh` runs `docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp` so container-written probe artifacts under `/out` remain owned by the host runner UID/GID and `trap 'rm -rf -- "$SCRATCH"' EXIT` removes `$SCRATCH` cleanly on unprivileged Linux runners without modifying `.github/workflows/release.yml`.
- **Step-1 -> Step-2 rollout boundary for `#2879` (draft-gated GitHub Releases)**:
  - **Step 1 (this change):** Controller admits `DRAFT_GATED_RELEASE_WORKFLOW_DIGEST` (`tests/fixtures/release-draft-gated-2879.yml`), while `.github/release.toml` remains unchanged (no `git_release_draft = true` yet) so intermediate `release-plz` releases are never stranded in draft before `.github/workflows/release.yml` can un-draft them.
  - **Step 2 (atomic follow-up after controller release):** In ONE commit, set `git_release_draft = true` in `.github/release.toml`, copy `tests/fixtures/release-draft-gated-2879.yml` byte-for-byte into `.github/workflows/release.yml`, and refresh `[proof.required_profile].reviewed_sources_digest` in `.decapod/config.toml`.
Keep the 25-minute Docker lifecycle limit and each platform's CLI parity gate. Change the release workflow, release-plz draft settings and reviewed source digest together. Drafts must not request latest status. A release needs a nonempty distribution manifest plus an archive and checksum file for each combination of Apple Darwin or GNU Linux with aarch64 or x86_64.

When a runner never starts, check the failed job for an empty step list, confirm the tag commit and rerun failed jobs on that same release run with gh run rerun RUN_ID --failed. If a probe fails, inspect its diagnostic before retrying. Leave the draft unpublished during recovery. An existing draft resumes through the upload path. Verify all four public downloads against their checksum files after publication. Do not move existing tags.

## Operating Plane 4 Witness Storage Recovery (#2885) & `0.206.x -

> 0.207.x` Branch Upgrades (#2883)

- **Diagnosing and recovering corrupt Plane 4 `witnesses.db` (`#2885`)**:
  1. Run `decapod system doctor check --format json`, `decapod state status --format json`, `decapod state witness inspect --format json`, or `decapod data database verify` (all read-only, non-mutating, pre-startup safe) to confirm `status: "corrupt"` and reason code (such as `WITNESS_DB_PAGE0_ZEROED`).
  2. Never manually delete `<repo>.decapod/.local/witnesses.db` (`INV-STORE-BOUNDARY`). Run `decapod state witness recover --format json` (or `decapod data database recover --preserve-original-at <quarantine-dir>`).
  3. Confirm the archived corrupt bytes and `quarantine-receipt.json` under `<repo>.decapod/.local/quarantine/` (or the custom quarantine dir) match `original_sha256`, and re-run `decapod system doctor check` and `decapod state status` to confirm `plane4_witness_health: "healthy"` and `journal_mode: "delete"` with zero `-wal`/`-shm` sidecars.
- **Upgrading multi-commit consumer branches from `0.206.x` to `0.207.x+` (`#2883`)**:
  - When a feature branch created under `0.206.x` is evaluated by `0.207.x+`, `decapod workspace ensure` or `decapod validate` automatically refreshes the four canonical entrypoint files (`AGENTS.md`, `CLAUDE.md`, `CODEX.md`, `GEMINI.md`) to the installed release while preserving user-authored sections. Commit the refreshed entrypoints on the existing branch (no branch recreation required); `ENTRYPOINT_COMMIT_DISCIPLINE` verifies historical `0.206.x` commits cryptographically against the published template registry.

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

## Operating Scoped Containment Recovery (#2880)

- **Reconciling interrupted operations & cold replacement recovery (`#2880`)**: Before a replacement worker replays an interrupted operation, evaluate `reconcile_lost_reply_before_replacement` against durable operation state, current `BoundaryPolicy`, effective `ScopedDispositionRecord`, and fresh independent target observations. On `ScopedInvestigationRequired` (duplicate/conflicting effects), halt retries and inspect target state; on `UnresolvedPendingReconciliation`, obtain a complete fresh observation rather than retrying automatically. Use `correlate_helper_revision_fanout` to contain only tasks with proven dependency on a defective helper revision (`#2737`) while keeping corrected-helper and sibling scopes operable, and `recover_for_cold_recipient` to resume eligible tasks without originating chat history.
- **Targeted verification**: Run `cargo test --locked --test scoped_containment_2880` to verify `#2880` (dispositions, layer separation, lost-reply reconciliation, helper fan-out correlation, cold recovery).

## Operating Required-Result Completeness Checks on Shared Obligations (#2895)

- **Diagnosing denied composed-integration discharge (`decapod rpc --op peer.integration.evaluate`)**: Inspect `required_results_diagnostics` alongside `violations` (`MissingRequiredResult`, `SupersededRequiredResult`, `StaleRequiredResultCandidate`, `ConflictingRequiredResults`, `UnauthorizedIntentAmendment`). `missing_required_results` lists expected inputs still lacking valid current evidence, `optional_results` separates non-required contributions, `authorized_replacements` records accepted replacements/resolutions, and `authorized_intent_changes` vs `rejected_intent_amendment_ids` distinguish principal-authorized scope changes from unauthorized attempts to drop required inputs.
- **Resolving missing, superseded, stale, or conflicting results**: Submit current evidence bound to the active `(intent_ref, base_sha, composed_head_sha)` for any missing required result, supply `supersedes_head_sha` + `authorized_replacement_ref` for authorized agent replacement, attach an explicit `ResultConflictResolution` when multiple active variants disagree, or record an explicit principal-authorized `IntentResultAmendment` when intent scope genuinely changes. Behavior-only intents with empty `required_results` continue operating unchanged without scheduling or model-selection configuration.

## Operating Load-Aware Preflight & VirtioFS Timeouts (#2901), Strictly-Behind Canonical Local Targets (#2682) & Verifier Recovery (#2882, #2871)

- **Handling local preflight or containerized VirtioFS timeouts under heavy load (`#2901`)**:
  - Serialize concurrent validations on a shared host using `decapod validate --wait-for-slot` or `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS=1`. Local `cargo fmt` preflight acquires the configured slot before executing and deduplicates repeated checks on the exact same clean commit.
  - When `LOCAL_PREFLIGHT_FMT_TIMEOUT_UNDER_LOAD` or `ENTRYPOINT_COMMIT_DISCIPLINE: TIMEOUT_UNDER_LOAD` fires on a heavily contended host or VirtioFS container mount, inspect load/slot concurrency and optionally raise `DECAPOD_LOCAL_PREFLIGHT_FMT_TIMEOUT_SECS` (up to `300`) or `DECAPOD_GIT_CAT_FILE_TIMEOUT_SECS` (up to `300`), then rerun `decapod validate`. Neither timeout is ever treated as a pass.
- **Operating `canonical_local_target = true` repositories under `INV-ROOT-ISOLATION` (`#2682`)**:
  - When `origin/<target>` advances after a PR merges and agents run `git fetch origin <target>` without touching the root checkout, both pre-merge `decapod validate` and post-merge `decapod todo done --validated --commit <sha>` read fetched `refs/remotes/origin/<target>` read-only while leaving `refs/heads/<target>` untouched.
  - If `STALE_ACCEPTED_BASE: LOCAL_TARGET_DRIFT` fires (`local_ahead_of_origin` or `diverged`), reconcile the operator checkout outside agent worktrees before revalidating or closing the task.
- **Recovering from `ACCEPTED_BASE_VERIFIER_FAILED` (`#2882`, `#2871`, `docs/agent/error-recovery.md`)**:
  - Use a 2-step monotonic fixture-pin PR (Step 1 pin backwards-compatible fixture field on base -> merge; Step 2 land fail-closed check) whenever Pass 1 fails solely due to an omitted backwards-compatible fixture field — zero `#2818` ceremony needed. Reserve `#2818` Layer B transitions (preferring `#2882`'s `--github-issue <N>` or Darkmatter Touch ID WebAuthn approval) for genuine behavioral breaks or exact-count pre-fix base assertions.

## Operating Consolidated Workstreams & OpenResearch Verification (#2856, #2857, #2479, #2781, #2811)

- **Migrated legacy SQLite prerequisites (`src/decapod/core/sidecar_state.rs`, `tests/ecdysis_v1_sidecar_empirical_eval.rs`)**: Legacy `status='done'` tasks imported via `seed_migrated_completed_ids` carry `migrated_no_proof: true` and block dependent task completion fail-closed (`VALIDATION_HISTORY_DEPENDENCIES_BLOCKED`) until repaired with verified commit-bound proof (`repair_completed_task_proof`, which clears `migrated_no_proof` upon attaching verified proof). Replaying an identical completion binding after a lost acknowledgement returns the existing receipt without inflating `proof_revision`.
- **OpenResearch package integrity (`docs/research/verify_research_packages.py`, `#2856`, `#2857`)**: Run `python3 docs/research/verify_research_packages.py` to verify all public OpenResearch packages, author contact metadata, and the immutable SHA-256 digest of `Authority_Is_Not_Intelligence.pdf` before publication.
- **Bazel lockfile & reviewed workflow digest hygiene (`.decapod/config.toml`, `MODULE.bazel.lock`)**: Verify `bazelisk query --lockfile_mode=error //:all` succeeds after any `Cargo.toml`/`Cargo.lock` change and keep `.decapod/config.toml` `reviewed_sources_digest` aligned with accepted `.github/workflows/*.yml`.

## Operating Opt-In `context.resolve` Display Modes & Rollback (#2822)

- **Default stability and explicit opt-in**: Existing callers continue receiving unchanged pretty-printed JSON from `decapod rpc --op context.resolve`. Supported readers may opt into `{"display_mode": "compact_json"}` (whitespace-only compaction) or `{"display_mode": "one_copy_display"}` (reversible same-reply deduplication for `standard`/`full` tiers) and expand via `decode_context_resolve_reply_str` / `expand_context_resolve_display_str` without session history.
- **Safe fallback and rollback**: Unsupported clients, minimal-tier requests (`tier: "minimal"`), error replies, small payloads that would grow, and invalid or ambiguous JSON automatically fall back to compact or original output without emitting a `display_only` wrapper. Rolling back a client requires only omitting `display_mode` (or setting `"display_mode": "default"`).
- **Offline verification**: Run `cargo test --locked --test context_resolve_display_2822 --test context_capsule_rpc` to exercise all negative controls, cold independent reader recovery, original receipt verification, and free offline local-backend (#2766) end-to-end behavior with zero network or external service dependencies.

## Operating Governed Merged-Worktree Pruning (`#2845`) & Local Validation Slot Coordination (`#2846`)

- **Reclaiming disk space from merged local worktrees (`#2845`)**:
  1. Preview eligible clean merged worktrees without mutating disk:
     `decapod workspace prune-merged --dry-run --format json` (or `--format text`).
  2. Verify classifications (`eligible_merged` vs `skipped_dirty`, `skipped_active_lease`, `skipped_unmerged`, `skipped_current_worktree`) and estimated reclaimable bytes.
  3. Execute governed removal: `decapod workspace prune-merged --format json` (removes only `eligible_merged` worktrees via `git worktree remove` + `git worktree prune`; root checkout, dirty trees, unmerged branches, active unexpired leases, and current `cwd` worktree are always preserved).
  4. When `decapod workspace ensure` fails with `WORKSPACE_DISK_SPACE_LOW`, inspect `eligible_merged_worktrees` and `prune_merged_hint` in the diagnostic output to reclaim merged worktrees before retrying.
- **Coordinating concurrent local `decapod validate` runs on a shared host (`#2846`)**:
  - Default behavior (`decapod validate`) remains non-blocking and emits a concise `stderr` notice if other local `decapod validate` processes are active on the host.
  - To serialize host-local validation runs without a daemon, pass `--wait-for-slot` (default `--max-local-slots 1`) or export `DECAPOD_VALIDATE_MAX_LOCAL_SLOTS=1` (or `2` on higher-capacity hosts).
  - Lockfiles live under `$TMPDIR/decapod-validate-slots/slot-<idx>.lock` (overridable via `DECAPOD_VALIDATE_SLOT_DIR`) and are automatically released by the OS kernel if a process exits or receives `SIGKILL`.

## Operating Local `SKILL.md` Preview, Declarative `[plugins]` Sync, Live Plugin Execution & Offline Receipt Replay (#2765, #2768, #2816, #2803)

- **Offline skill authoring preview (`#2765`)**: Run `decapod ext skill-preview path/to/SKILL.md --format json` completely offline before creating an account or uploading. Inspect `artifact_state: "valid_author_draft"`, `content_sha256`, `requested_capabilities`, `compatibility`, `inert_text_audit`, and any actionable validation `errors`.
- **Declarative project pinning & idempotent sync (`#2768`, `#2816`)**: Declare explicit versions under `[plugins]` (`enabled`, `pins`, optional `provider_overrides`) in `.decapod/config.toml` with zero tokens or secrets. Run `decapod plugin login` then `decapod plugin sync --repo` to reconcile pinned versions via `#2768`; repeating `decapod plugin sync --repo` yields an identical `state_digest_sha256` with `downloads_performed: 0`. Pin conflicts, incompatible targets, unavailable versions, and missing entitlements are reported without mutating config or initiating purchases.
- **Governed live invocation, emergency hold handling, Ring-0 `govern watcher run` & offline receipt verification (`#2816`)**: Execute admitted plugins via `decapod plugin run <listing_id> <method> [--operation <op>] [--params <JSON>]` or through project-opted-in routed legacy surfaces (`decapod qa selective-test`, `decapod rpc --op eval.rubric`), while Ring-0 `decapod govern watcher run` and mandatory `decapod eval --stdin --format json` remain offline-native with zero optional binaries. Releases placed on emergency security hold fail closed across install, sync, restore, rollback (`MARKET_ROLLBACK_TARGET_HELD`), and live execution (withholding mid-flight results via `MARKET_RUN_HELD_MID_FLIGHT` with zero receipt) while surfacing honest `offline_exposure_disclosure`. After uninstall, logout, or issuer shutdown, verify historical install (`rcpt-...`) or run (`run-...`) receipts completely offline via `decapod plugin verify-receipt <receipt_id> --format json`.
- **Verification suite**: Run `cargo test --test host_marketplace_live_execution_2765_2768_2816`, `cargo test --test wave2a_marketplace_plugin_machines`, and `cargo test --test slim_kernel_constitution_provider` to verify `#2765`, `#2768`, `#2816`, emergency security holds across two device profiles, mid-run refund isolation, published CLI parity, and clean-machine `official.handoff@1.0.0` end-to-end execution and second-device restore.

## Operating Fast Local Pre-Push Preflight (#2848) & Two-Step Release CLI Parity Activation (#2849)

For a Linux release archive, check both the parity receipt and the script's
exit status (#2910). The container writes probe results under `/out` as the
runner's numeric UID and GID, with `HOME=/tmp`. This lets the runner remove
the nested results on both success and rejection. A passing receipt followed
by a cleanup error still blocks upload. Run
`cargo test --locked --test release_cli_parity_2849` to exercise both paths.

- **Recovering from local pre-push preflight failures (`#2848`)**:
  - **`LOCAL_PREFLIGHT_GOVERNANCE_FAILED`**: Record current-PR falsifiable claims (`decapod govern artifacts claim --id <id> --statement "..." --falsifier "..." --status open --proof-ref <path>`), ensure plan (`decapod govern plan approve`) and trajectory (`decapod govern trajectory init`) sections plus canonical `spec_reviews` and checkpoints are present in `.decapod/governance.json`, commit, and rerun `decapod validate`.
  - **`LOCAL_PREFLIGHT_FMT_FAILED`**: Run `cargo fmt --all`, checkpoint (`decapod govern artifacts checkpoint`), commit, and rerun `decapod validate`.
- **Two-step rollout of `.github/workflows/release.yml` CLI parity gate (`#2849`)**:
  - **Step 1 (this PR)**: Ships executable `assets/tools/verify_release_cli_parity.sh`, tests real `.tar.xz`/`.tar.gz` archives and stripped negative controls (`tests/release_cli_parity_2849.rs`), stages exact successor workflow `tests/fixtures/release-cli-parity-2849.yml`, and admits `RELEASE_CLI_PARITY_WORKFLOW_DIGEST` (`sha256:4a573ff0...`) in `src/decapod/core/readiness_profile.rs` while leaving live `.github/workflows/release.yml` untouched for the active controller.
  - **Step 2 (follow-up after next controller release cuts)**: Promote `cp tests/fixtures/release-cli-parity-2849.yml .github/workflows/release.yml`, reconcile `.decapod/config.toml` `reviewed_sources_digest`, and validate cleanly under the new release so every `build-local-artifacts` target executes `verify_release_cli_parity.sh` before `Upload artifacts`. Operators can also run `bash assets/tools/verify_release_cli_parity.sh --archive <archive> --cargo-toml Cargo.toml --source-cli src/decapod/cli.rs [--reference-binary <ci-bin>]` locally against any downloaded release archive.

## Operating Owner-Authorized Layer B Contract Transitions (#2818), Multi-GiB Snapshot Diagnostics (#2817) & Go Dual-Root Suites (#2821)

- **Authorizing an intentional breaking behavioral contract transition (`#2818`)**:
  1. Inspect the exact failing verifier path(s) from `ACCEPTED_BASE_VERIFIER_FAILED` and prepare the read-only transition subject:
     `decapod govern policy contract-transition prepare --path <retired-test-path> --reason "<rationale>" --format json`
  2. Have a human repository owner/maintainer sign the exact subject using an external Ed25519 PKCS#8 private key whose public key is registered in accepted-base `.decapod/repository-policy-signers.json` (or machine-local `~/.config/decapod/maintainer-signers.json` for local/solo repos):
     `decapod govern policy contract-transition sign --key-id <owner-key-id> --private-key <external-key.pk8> --path <retired-test-path> --reason "<rationale>" --output /tmp/transition-receipt.json`
  3. Consume the verified receipt (or verify a live GitHub PR maintainer APPROVED review / Cloud governance decision):
     `decapod govern policy contract-transition consume --receipt /tmp/transition-receipt.json --format json`
     (or pass inline via `DECAPOD_CONTRACT_TRANSITION_APPROVAL=<json> decapod validate`).
  4. Audit active/rejected transitions with `decapod govern policy contract-transition status --format json`, revoke early with `decapod govern policy revoke --id <approval-id>`, and re-run `decapod validate`; any edit to the replacement verifier file or advance of `accepted_base_sha` automatically invalidates the transition and requires fresh owner authorization.
- **Triaging multi-GiB snapshot materialization timeouts (`#2817`)**: If `decapod validate` reports `bounded material Git query failed: TimedOut`, inspect the emitted `subcommand`, `class` (`metadata` 60s vs `materialization` 300s), `elapsed_ms`, and `timeout_ms` to distinguish host I/O saturation during `bundle create`/`bundle unbundle` from outer `DECAPOD_VALIDATE_TIMEOUT_SECS` exhaustion.
- **Operating Go repositories under `repo.pr-readiness.v1` (`#2821`)**: Standard Go commands (`go build ./...`, `go vet ./...`, `go test ./...`, `go test ./internal/backend`) remain intact in Pass 1 dual-root verification while keeping candidate production `.go` edits out of Pass 1 overlays and continuing to enforce accepted-base `*_test.go`, `testdata/*`, and dedicated `tests/` files.

## Container policy refs for local validation (#2785)

If canonical local validation reports `LOCAL_TARGET_UNAVAILABLE`, compare the configured local branch, its remote-tracking ref and detached HEAD inside the policy view. All three must equal the captured accepted object. Recreate the view on target movement. Leave the host checkout, remotes and protected branch untouched.

## Remote knowledge revision (#2795)

Use the saved session of the selected repository. Treat a failed read as unknown. Check the repository, access and ref name before retrying. Compare both generation and target so a delete and recreate cannot be mistaken for continuity.

## Merging a verified pull request (#2783)

Check the accepted base configuration and the forge rules for the current PR head and target. When all required checks and approvals are satisfied, use the protected merge route and read back the accepted result. If the accepted repository sets `[governance].require_human_pr_review = true`, stop for that review. Revalidate when either revision changes. If the provider response is lost, query the PR and target before another merge attempt.

### Docker lifecycle build time (#2642)

The Docker job previously exhausted a 15-minute allowance while Rust was still compiling. Allow 25 minutes for the complete job. A hosted runner that never starts is a separate capacity failure. First release the controller with the new digest. Activate the reviewed one-line change only after verifying the released controller. Keep the original workflow during this first step.

## First sidecar publication and completion reads (#2800)

A newly initialized store can publish its first task to an empty bare sidecar. Attaching an empty replacement to an established local frontier requires explicit recovery or migration. Preserve the local tip and investigate the missing remote history before retrying.

## Extending active sidecar reviews (#2596)

For more validation time under the same owner, use `todo renew --heartbeat` and check the current deadline with `todo claim-status`. An extension preserves the active review and its resume handle. A shorter request leaves the deadline in place. Confirm the review with `govern plan reflect --status` and `govern plan check-execute`.

Ordinary renewal rotates the lease generation and requires a new review. After expiry obtain a new claim. Upgrading cannot reconstruct an earlier deadline already discarded by an older writer.

## Sidecar task lease conflicts (#2799)

After a blocked claim, use `todo claim-status` to inspect current custody. The reported owner or generation may have changed since the refusal. After release or expiry, obtain a successful claim before beginning work.

## Typed password scans in large files (#2814)

An incomplete typed binding check still blocks validation. Recheck the complete file with the updated detector. A large release changelog must scan successfully when it contains no findings.

## Git discovery during journal updates (#2805)

Discovery checks the filesystem on every call. Initializing a parent repository or attaching a worktree takes effect on the next lookup. Concurrent journal attachment checks compare every submitted reference and verify the nine journal records for initialization plus eight updates.

## Operating the Immutable, Signed, Revision-Pinned Memoria Constitution Store (#2767, #2766)

- **Zero-plugin offline default**: Slim Decapod binaries operate completely offline using `core/KERNEL_ORIENTATION` and embedded `docs/agent/*.md` with zero plugins and zero Constitution Memoria store required (`decapod constitution provider status` reports `KernelOnly`).
- **Provisioning & pinning `~/.local/decapod/constitution` (`DECAPOD_CONSTITUTION_HOME`)**: Convert a Constitution JSON release into an immutable bare Git Memoria repository via `convert_constitution_json_to_memoria_repo`, stage and atomically activate it via `stage_and_activate_corpus`, and pin `provider_id`, `pinned_version`, `pinned_revision`, `pinned_content_digest`, `store_id`, and `required = true` under `[constitution]` in `.decapod/config.toml`. Query read-only via `decapod constitution {get,list,search,links,provider status}`.
- **Upgrades, explicit rollback/restore, revocation & historical verification**: Upgrade via `stage_and_activate_corpus` (atomic staging protects the active revision on interruption), roll back explicitly via `rollback_active_corpus` or `restore_corpus_revision` (never silent downgrade), and revoke defective releases via `revoke_corpus_revision` or clear active state via `uninstall_active_corpus`. Current work fails closed on revoked/uninstalled pinned releases while offline audit/replay uses `verify_historical_revision` (`admissible_for_current_work: false`).
- **Verification suites**: Run `cargo test --test constitution_memoria_qualification_2767`, `cargo test --test slim_kernel_constitution_provider`, and `cargo test --test wave2a_marketplace_plugin_machines` to verify 241-node 1:1 behavioral equivalence, lifecycle/failure matrix, multi-store isolation, and Wave 2A/2B parity.

## Operating Unified Darkmatter / Memoria Cloud Repositories & Inverted Dependency Cascades (`#2725` Part 2)

- **Operating `[repo].backend = "darkmatter"` (alias `"cloud"`) via Memoria Cloud**:
  - Hosted repositories configured with `[repo].backend = "darkmatter"` (or accepted alias `"cloud"`, serialized canonically as `"darkmatter"`) execute `todo`, `knowledge`, `policy`, and validation state operations directly through `memoria-core 0.5.0` (`CloudObjectStoreBackend` + `DactylCloudTransport` -> `dactyl-db` -> Propodus `propodus_memoria_write_v1` / `propodus_memoria_read_v1`) without requiring a `.git` repository for storage or creating local `.decapod/data/decapod.db` or sibling `<parent>/<project>.decapod` stores.
  - Authentication and scope boundaries remain fail-closed: unconfigured or unauthenticated sessions refuse work without silent local SQLite fallback or silent uploads; credential-bearing origin URIs (`user:pass@host`) are rejected before transport construction; HTTP 401/`PGRST301` revokes stale local session state (`RestartRequired`) while 403 preserves authorization denial without leaking raw backend messages.
  - Mixed worktrees honor the invoking workspace's declared backend (`[repo].backend = "local"` linked worktrees under a Darkmatter root stay local; Darkmatter worktrees under a local root stay cloud).
- **Verifying the inverted crate graph & offline/loopback cloud proofs**:
  - Run `cargo test --locked --test release_dependency_policy --test darkmatter_memoria_cloud --test cloud_cli_boundary --test cloud_supabase_boundary --test cloud_dpop_e2e_1878 --test state_backend_e2e --test init_config_behavior` plus `cargo check --no-default-features --lib` and `python3 -m unittest assets/tools/test_cascade_upgrade_deps.py -v` to verify the single-hop `decapod -> memoria-core -> dactyl-db` dependency graph, loopback Propodus Migration 137 wire compatibility + 1 MiB archive batching, zero regressions in Part 1 local sidecar mode, and offline cascade updater behavior with zero live production mutations.
  - When upstream `memoria-core` releases advance (including future `dactyl-db` transitive bumps), `python3 assets/tools/cascade-upgrade-deps.py --apply --update-bazel-lock` updates `memoria-core` in `Cargo.toml`, refreshes `Cargo.lock` via `cargo update -p memoria-core`, and synchronizes both `memoria-core` and transitive `dactyl-db` lockfile pin assertions in `tests/release_dependency_policy.rs`, `MODULE.bazel.lock`, and `.decapod/managed/specs/INTERFACES.md`.

## Operating Live Cross-Repo Release Cascade v2 Workflows (`cicd_01matfabfjfjktah`)

- **Step-2 v2 live activation complete on `v0.204.1`**: `.github/workflows/emit-release-cascade.yml` (`sha256:402ef104...`) and `.github/workflows/cascade-upgrade.yml` (`sha256:4c1d9b62...`) are now LIVE on `DecapodLabs/decapod` matching `v0.204.1`'s compiled `readiness_profile.rs` SHA-256 digests while leaving `.github/workflows/release.yml` and `.github/workflows/ci.yml` untouched.
- **Per-target outbound release dispatch**: Every published `DecapodLabs/decapod` GitHub Release (or manual `workflow_dispatch` with `tag`) runs `Emit release cascade` with independent per-target GitHub App token minting for `DecapodLabs/{pincher,darkmatter,homebrew-tap}`, dispatching cleanly to every configured target and logging per-target status in `$GITHUB_STEP_SUMMARY`.
- **Automated `memoria-core -> dactyl-db` convergence**: `Cascade dependency upgrade` runs automatically on `upstream-release-published` dispatch, every 2 hours (`cron: '23 */2 * * *'`), or manual `workflow_dispatch` (`dry_run`), running `assets/tools/cascade-upgrade-deps.py --apply --update-bazel-lock`, refreshing `INTERFACES.md` + `reviewed_sources_digest` + `.decapod/governance.json` checkpoints with pinned `decapod`, and committing verified signatures to `cascade/deps-upgrade` via GitHub GraphQL `createCommitOnBranch` with `fix(deps): cascade upgrade (...)` titles to trigger `release-plz`.

## Operating `DecapodLabs/decapod` on Memoria Sidecar & Remote Sync Safety (#2736)

- **Repository sidecar cutover (`DecapodLabs/decapod` -> `DecapodLabs/decapod.decapod`)**: `.decapod/config.toml` explicitly pins `[repo].backend = "local"` and `[state].backend = "sidecar"` (`suffix = ".decapod"`, `private_only = true`, `remote_provisioning = "manual"`, `sync_interval_secs = 30`). Operator hosts run `decapod state migrate` once to retire legacy `.decapod/data/decapod.db` into sibling `../decapod.decapod` (retaining `.decapod/data/decapod.db.pre-v1-backup` for rollback) and push `refs/decapod/*` to private `DecapodLabs/decapod.decapod` (`refs/decapod/meta/manifest`, `refs/decapod/frontier/active`, `refs/decapod/leases/*`, and `refs/decapod/migration/sqlite-export/*`).
- **Remote sync safety & bounded read latency**: `SidecarStateRepo::fetch_control_refs` stages fetches under `refs/remotes/<remote>/decapod/*` so attaching an unseeded remote never deletes local frontier tasks or active leases, while `todo fleet` evaluates all claims against one frontier snapshot (`load_active_frontier_snapshot` + `dependency_readiness_from_frontier`) with 2s network read-fetch coalescing rather than executing O(N) sequential SSH fetches.

## Operating Cross-Repo Release Cascade v2 Step-1 Admission & Lockstep Dependency Convergence (`cicd_01marb4dgcjf7754`)

- **Local & automated lockstep convergence (`assets/tools/cascade-upgrade-deps.py`)**: Run `python3 assets/tools/cascade-upgrade-deps.py --dry-run --json` to evaluate latest `DecapodLabs/memoria` (`memoria-core`) and its declared exact `dactyl-db` pin (never advancing `dactyl-db` ahead of `memoria-core`), and `python3 assets/tools/cascade-upgrade-deps.py --apply --update-bazel-lock --json` to synchronize `Cargo.toml`, `Cargo.lock`, `tests/release_dependency_policy.rs`, `MODULE.bazel.lock`, and the bounded `<!-- decapod-upstream-pins:start/end -->` block in `.decapod/managed/specs/INTERFACES.md`. Verify offline fixtures via `python3 -m unittest discover -s assets/tools -p 'test_*.py' -v`.
- **Two-step v2 workflow activation sequence (`v0.204.1`)**:
  1. **Step 1 v2 (this PR)**: Ships the hardened `cascade-upgrade-deps.py` + tests, stages the hardened v2 workflows in `tests/fixtures/{emit-release-cascade,cascade-upgrade}.yml`, admits their exact SHA-256 digests (`402ef104...` and `4c1d9b62...`) in `src/decapod/core/readiness_profile.rs`, leaves `.github/workflows/` unchanged so `decapod v0.204.0` validates cleanly, and merges with `fix(release):` so `release-plz` cuts `v0.204.1`.
  2. **Step 2 v2 (follow-up after `v0.204.1`)**: Copies `tests/fixtures/{emit-release-cascade,cascade-upgrade}.yml` byte-for-byte into `.github/workflows/`, adds both non-PR workflows to `tests/source_ci_profile_policy.rs`, reconciles `.decapod/config.toml` `reviewed_sources_digest`, and validates under `v0.204.1`.
- **Staged v2 runtime guarantees**: Once activated in Step 2, `emit-release-cascade.yml` mints independent per-target App tokens for `pincher`, `darkmatter`, and `homebrew-tap` (so an uninstalled repo never blocks dispatch to the others), and `cascade-upgrade.yml` opens GitHub-verified signed PRs (`createCommitOnBranch`) titled `fix(deps): cascade upgrade (...)` with synchronized `MODULE.bazel.lock`, reconciled `reviewed_sources_digest`, refreshed `INTERFACES.md` living-spec pin block, and valid `.decapod/governance.json` checkpoints.

## Operating Canonical `[repo].backend = "local"` (Memoria Sidecar) & Repo-by-Repo Lift-and-Shift ETL Cutover (#2725, #2722)

- **Fresh repository setup**: Run `decapod init` (defaults to `--backend local`; compatible aliases `--backend state` and `--backend sidecar` normalize identically). Decapod writes `[repo].backend = "local"` and `[state].backend = "sidecar"` into `.decapod/config.toml`, creates sibling `<parent>/<project>.decapod`, and executes `todo`, `knowledge`, `workspace`, `rpc`, `session`, and `validate` with zero `.decapod/data/decapod.db` files created. Confirm with `decapod state status --format json` (`resolved_backend: "local (memoria sidecar)"`).
- **Repo-by-repo lift-and-shift ETL cutover for existing `.decapod/data/decapod.db` repositories**:
  1. Inspect current state: `decapod state status --format json` (reports `resolved_backend: "local (legacy sqlite — run decapod state migrate)"` while keeping pre-migration data safely readable).
  2. Preview ETL without disk writes: `decapod state migrate --dry-run --format json`.
  3. Execute verified cutover: `decapod state migrate --format json` (freezes SHA-256 backup at `.decapod/data/decapod.db.pre-v1-backup`, migrates all SQLite tables + `.decapod/memoria/` to `<parent>/<project>.decapod` and Plane 4 witnesses to `.decapod/data/witnesses.db`, verifies parity, updates `.decapod/config.toml` to `[repo].backend = "local"` + `[state].backend = "sidecar"`, persists `migration_receipt.json`, and retires active `.decapod/data/decapod.db`).
  4. Independently verify: `decapod state verify --format json` (`verified_ok: true`, `backup_sha256_intact: true`).
  5. Attach private sibling remote (from `remote_provisioning_steps`): `gh repo create <org>/<project>.decapod --private --description "Decapod state, orchestration & knowledge store for <project>"`, `git -C "<parent>/<project>.decapod" remote add origin "https://github.com/<org>/<project>.decapod.git"`, `git -C "<parent>/<project>.decapod" push --all origin`.
- **Cold-interruption recovery & single-writer cutover safety**: `decapod state migrate` holds an exclusive lock (`.decapod/data/state-migrate.lock`) and fences concurrent SQLite and Sidecar mutations with `MIGRATION_IN_PROGRESS` until verified `migration_receipt.json`, atomic config update, and `decapod.db` retirement complete. If a migration is interrupted mid-flight, `decapod state status --format json` surfaces `migration_in_progress: true` and `resolved_backend: "local (migration interrupted — resume with decapod state migrate or decapod state rollback)"`; operators either resume cleanly (`decapod state migrate`) with zero duplicates or abort non-destructively (`decapod state rollback`).
- **Non-destructive rollback**: Run `decapod state rollback --format json` (valid after both completed and interrupted migrations) to verify `.decapod/data/decapod.db.pre-v1-backup` SHA-256, restore `.decapod/data/decapod.db`, clear any `migration_checkpoint.json`, and switch `.decapod/config.toml` to `[repo].backend = "sqlite"` + `[state].backend = "sqlite"` while preserving `<parent>/<project>.decapod` intact.

## Operating Cross-Repo Release Cascade & Dependency Auto-Updates (`data_01maqan6xdej0s4c`)

- **Two-step governed workflow rollout (Step 1 vs. Step 2)**:
  - **Step 1 (this PR)**: Ships `assets/tools/cascade-upgrade-deps.py`, its unit test suite `assets/tools/test_cascade_upgrade_deps.py`, exact-digest controller admission in `src/decapod/core/readiness_profile.rs` and `src/decapod/core/init_reconciliation/mod.rs`, and the exact Step-2 workflow fixtures at `tests/fixtures/emit-release-cascade.yml` and `tests/fixtures/cascade-upgrade.yml` without modifying `.github/workflows/*` so the active `v0.203.3` controller validates cleanly under `decapod.pr-readiness.v1`.
  - **Step 2 (follow-up after next controller release)**: Promotes `tests/fixtures/emit-release-cascade.yml` and `tests/fixtures/cascade-upgrade.yml` byte-for-byte into `.github/workflows/` and reconciles `.decapod/config.toml` `reviewed_sources_digest` + `tests/source_ci_profile_policy.rs` once a Decapod release carrying `validate_cascade_workflows()` is cut.
- **Local & automated dependency convergence (`assets/tools/cascade-upgrade-deps.py`)**: Operators can check upstream `dactyl-db` and `memoria-core` readiness locally via `python3 assets/tools/cascade-upgrade-deps.py --dry-run --json` and run offline tests via `python3 -m unittest discover -s assets/tools -p 'test_*.py' -v`. Whenever `dactyl-db` or `memoria-core` advances on both GitHub Releases and `crates.io` (with `memoria-ai` parity), `--apply` updates `Cargo.toml`, refreshes `Cargo.lock`, and synchronizes exact `Cargo.lock` SHA-256 checksums in `tests/release_dependency_policy.rs`.
- **Planned Step-2 runtime automation (`tests/fixtures/{emit-release-cascade,cascade-upgrade}.yml`)**: Once activated in Step 2, `emit-release-cascade.yml` will notify `DecapodLabs/{pincher,darkmatter,homebrew-tap}` on GitHub Release publication (or manual `workflow_dispatch`, emitting `skipped_unconfigured` when cross-repo App credentials are absent), and `cascade-upgrade.yml` will reconcile `dactyl-db` and `memoria-core` on `upstream-release-published` dispatch, every 2 hours (`cron: '23 */2 * * *'`), or manual `workflow_dispatch` (`dry_run`), opening/updating PR branch `cascade/deps-upgrade`.

## Agent-First Repository Onboarding (`#2710`)

- **Human setup step**: Install once via `brew install DecapodLabs/tap/decapod` (or Cargo/Nix secondary options), open a coding agent in the repository, and paste `use decapod in this repo`.
- **Agent onboarding workflow**: Run `decapod onboarding --format json` first (strictly read-only, zero network calls, zero mutations). On `initialized_resume`, resume via `decapod docs ingest`, `decapod session acquire`, `decapod rpc --op agent.init`, and `decapod workspace status` without reinitializing `.decapod/`. On `uninitialized_bootstrap`, inspect any flagged `existing_instruction_files` to preserve project instructions and authority, consult `decapod docs show product-field-guide --source embedded` as factual product context, preview with `decapod init with --dry-run --backend local`, initialize with `decapod init with --backend local`, and blend any backed-up `*.bak` project rules into `.decapod/OVERRIDE.md`.

## Operating Observed-Failure Regression Fixture Qualification (`decapod qa eval`, #2696)

- **Session-native regression fixture workflow (no slash command or new daemon)**:
  1. Generate a bounded, redacted, proposal-only scenario fixture from an authorized redacted observation/trace via `decapod qa eval propose-fixture --input-file <bundle.json>` (or `eval::propose_regression_scenario_fixture`); inspect `weakness_findings` and resolve any blocking self-serving assertion or missing observable-effect diagnostics before admitting required cases under existing governance.
  2. Freeze admitted `regression`, `adversarial`, and `holdout` (with immutable `holdout_frozen_digest`) cases alongside `--execution-mode`, `--subject-repo`, `--baseline-revision`, `--candidate-revision`, `--baseline-subject-digest`, `--candidate-subject-digest`, `--policy-hash`, `--compiler-hash`, `--test-suite-hash`, and `--replay-fidelity-limit` in `decapod qa eval plan`.
  3. Ingest exact baseline (reproducing the independent deterministic failure) and candidate (passing independent deterministic checks) runs via `decapod qa eval ingest-run`, record optional versioned advisory model grader evaluations via `decapod qa eval judge --advisory-only --judge-model-id ... --judge-prompt-hash ...` to track disagreement/unknown/sensitivity without granting proof, run `decapod qa eval aggregate` and `decapod qa eval gate --mark-required`, and verify exact-subject non-invalidation with `eval::verify_regression_fixture_proof`.
  4. Feed only the compact typed evidence (`RegressionProofVerdict` / `typed_evidence_digest`, `grants_readiness = false`) into existing causal-graph or governance trajectory projections; whenever input, test, policy, compiler, repo, revision, or subject digest changes, re-run verification against the exact new candidate rather than reusing invalidated proof.
  5. Group comparable redacted failure observations across `EvalRun`, `ImportedPortableObservation`, `IncidentRootCauseBundle`, verification checks, and authorized `MemoriaRecall` sources via `eval::group_failure_families` (validated with `eval::verify_failure_family_index`) to investigate recurring families, changed inputs, classification corrections, identity conflicts, missing-identity gaps, and post-repair recurrences without introducing a clustering daemon or closing obligations on unrelated successes.

## Multi-Channel Release Convergence Verification & Local Shadowing Remediation (#2675)

- **Post-release verification gate:** Run `python3 assets/tools/verify_release_convergence.py --version <X.Y.Z> --check-local` after any release cut. A green native GitHub Release workflow alone is never treated as release completion (`native_only_partial: true` exits non-zero until crates.io, Cargo Binstall, GitHub Releases, Homebrew Tap, Nix/Cachix, and GHCR all report matching `<X.Y.Z>` artifacts and digests).
- **Human vs CI installation split:** Prefer Homebrew (`brew install decapodlabs/tap/decapod` / `brew upgrade decapodlabs/tap/decapod`) for human workstation installs and reconcile any stale `~/.cargo/bin/decapod` binaries so old versions cannot silently shadow Homebrew on `PATH`. Consumer CI workflows use exact-version, SHA-256-verified GitHub Release archives pinned to `AGENTS.md` rather than floating `cargo binstall`.

## Native release of container recovery

For v0.201.0, verify the merged Cargo version and tag target before native publication. Keep the signed v0.200.0 tag intact. Record native archive digests separately from registry, Nix cache and container availability while #2675 remains open.

## Running `decapod validate` & `qa verify recover` Inside Launched Container Workspaces (#2677, #2678, #2679, #2686)

- Executing the launch command printed by `decapod workspace ensure --container` creates `.decapod/backups/container-store.XXXXXX/decapod.db` (automatically classified as `runtime_ephemeral` so commit-often never blocks), seeds `{store_root}/workspace-leases` inside the tmpfs mount, preserves worktree authoring custody across host-to-VM device/inode changes without manual `decapod workspace attach`, automatically scales the default outer `decapod validate` timeout floor from configured `[proof.repository_contract.executions.*] timeout_seconds` (bounded at `3600s`, overridable via `DECAPOD_VALIDATE_TIMEOUT_SECS`), and normalizes ephemeral validation epoch IDs, readiness temp dirs, lease countdowns, durations, and timestamps during `decapod qa verify recover` so identical passing runs do not falsely fail with `"validate output hash changed"`.

## Operating Live `[repo] backend = "state"` Workflows, Containers & Multi-Agent Sync (#2647, #2649, #2650, #2652, #2660)

- **Fresh repo onboarding (`decapod init --backend state`)**: Initializes `.decapod/config.toml` (`[repo] backend = "state"`) and sibling bare `<parent>/<repo>.decapod` without creating `.decapod/data/decapod.db`. Ordinary `docs ingest`, `session acquire`, `rpc --op agent.init`, `rpc --op context.resolve`, `todo add/list/get/claim/comment/edit/renew/yield/release/handoff/done/archive/heartbeat/presence`, `data knowledge add/search/show/promote`, `workspace status/ensure/attach/detach`, and `validate` run directly against `<repo>.decapod` + host-local `<data_root>/witnesses.db`.
- **Post-migration cutover operation**: After `decapod state migrate` switches `[repo].backend = "state"`, the frozen pre-migration `.decapod/data/decapod.db` is never opened or written by ordinary CLI, RPC, workspace, container, or validation runs (remaining byte-for-byte identical for instant non-destructive `decapod state rollback` if ever needed).
- **Multi-agent bare/remote sidecar collaboration**: Set `[state] remote_url = "<remote-url>"` in `.decapod/config.toml` across clones sharing a remote `<repo>.decapod` repository. Reads (`todo list/get`, `data knowledge search/show`, `todo presence`, `policy list`) automatically perform best-effort remote fetches across `frontier/*`, `leases/*`, `resources/*`, `policy/*`, `governance/*`, `presence/*`, and `writers/*`, while claims race cleanly over atomic multi-ref CAS with exactly one winner and zero `decapod.db` contention.
- **Container execution without SQLite backups**: In `state` mode, container workspaces (`workspace::container_workspace_launch_command` and `plugins/container.rs::build_docker_spec`) bind-mount `<parent>/<repo>.decapod` directly and never require `[governance.db_maintenance]` `db.backup` authority or a `decapod.db` snapshot copy.
- **Registry-pinned release packaging (`#2675`)**: `Cargo.toml` pins `memoria-core = "=0.5.0"` from crates.io with matching `Cargo.lock` registry checksum and synced `MODULE.bazel.lock`, keeping `cargo package --locked --no-verify`, Nix `buildRustPackage` (`flake.nix` `cargoLock.lockFile` without Git `outputHashes`), and GHCR release workflows green without Git-only dependency blockers. `.config/build/bazelrc` mirrors `.cargo/config.toml`'s `[profile.dev]` `-Copt-level=1` setting so Bazel-compiled `decapod` CI binaries stay well below the 128 MiB custody artifact member bound (`~76 MiB` vs `134,217,728` B) while preserving dev assertions.

## Local container validation without database backup (#2592, #2641)

If snapshot preparation is denied, retain the lease, commit the reviewed branch and invoke the local runner from the canonical checkout with the branch, task and exact revision. Run full validation in the container and recheck the candidate and accepted base before publishing. No database backup is necessary.

## Measured tool lookup in shared installations (#2645)

Declare the executable and every required helper in the accepted platform contract. A shared search path can include a missing foreign platform program directory. Missing selected tools, other missing directories and broken links remain errors. Owned links expire with the proof scratch directory.

## Historical evidence read boundaries

When a source trace requires a restart, discard earlier pages and run
the original immutable selector with no cursor. Inspect decision coverage
even if link paging finished. A bounded partial scan does not justify a
negative result. To cross-check file contributions at a selected revision,
use `git --literal-pathspecs log --no-renames "$commit" -- "$path"`.
If Git history is incomplete, withhold conclusions about who changed the file.
On WORK_CLAIM_OBSERVATION_CHANGED, repeat the read after
concurrent updates settle. If the run is absent, check the
workspace and store association before looking for a missing task. Never renew a lease to refresh a read.

A successful `decapod govern project-check` records only prerequisites.
For STALE_VALIDATION_EVIDENCE preserve the prior trajectory and follow
the reported recovery to start a fresh run. Publication still requires
`decapod validate` against the accepted target and exact candidate.

# Operations

## Operating `[repo] backend = "state"`, Pre-Cutover Migration & Embedded `changelog_reader` (#2648, #2650, #2652, #2660)

- **Opting into `[repo] backend = "state"` without breaking `"local"` or `"darkmatter"`**: Run `decapod init --backend state` (alias `sidecar`) to configure `[repo] backend = "state"` and auto-provision the adjacent bare `<parent>/<repo>.decapod` sibling state/knowledge/orchestration repo plus host-local `<data_root>/witnesses.db`, then inspect status via `decapod state status --format json`. Legacy `"local"` (SQLite) and `"darkmatter"` (hosted cloud) repositories remain untouched and first-class; no `v1.0.0` tag is required.
- **Migrating, verifying, and rolling back existing `.decapod/data/decapod.db` stores**: Run `decapod state migrate --dry-run` to inspect table/row/bloat counts, `decapod state migrate` to stream all tables with O(N) keyset pagination into `<repo>.decapod` + `witnesses.db` and atomically switch `[repo].backend = "state"` (measured on real 838.49 MiB `decapod.db`: 26.74s, 244.9 MB peak RSS, 25.93x smaller), `decapod state verify` to check 100% of table row counts and SHA-256 digests plus `git fsck --full`, and `decapod state rollback` to restore the exact pre-migration `decapod.db` and `[repo].backend = "local"` without deleting `<repo>.decapod`. Set `DECAPOD_AUDIT_READ_EVENTS=1` only when explicit SQLite audit logging of read/init operations is needed.
- **Checking embedded changelog notices & `crates.io` updates**: Agents run `decapod docs ingest && decapod session acquire && decapod docs changelog --check-update` at startup (or `decapod docs changelog --since <ver> --limit N --format json`) to inspect recent embedded releases, deprecation/sunset/config-migration notices, and `crates.io` latest-version status offline-safely; version detection remains informational only and never authorizes a toolchain change.

## Recovering Removed Versioned Host-Toolchain Paths Without Deadlock (#2633)

- **Refreshing after a host package-manager upgrade**: When a local repository's accepted `.decapod/config.toml` pins a removed versioned host binary (e.g. `/opt/homebrew/Cellar/node/26.11.1/bin/node` failing with `MISSING_REQUIRED_PROOF_ADAPTER`), update only the missing `program`, `toolchain_files`, and `environment.PATH` entries in an isolated Decapod workspace to the installed newer version or stable symlink within the same package-manager family (e.g. `/opt/homebrew/opt/node/bin/node`), recompute `reviewed_commands_digest`, commit, and run plain `decapod validate`. Validation admits the non-weakening refresh autonomously without `POLICY_TRANSITION_DECISION_REQUIRED`, executes the proof suite under the refreshed binary, and binds the new `invocation_digest` and `toolchain_digest`.

## Operating Freehand Executable Governance & Composed Fleet Lifecycles (#2612, #2613, #2614, #2615, #2591)

- **Minimal host instructions & on-demand help (`#2612`)**: Regenerate managed host blocks via `instruction_surface::regenerate_managed_file_preserving_user_content` so user-authored team notes remain intact while optional procedures live under `on_demand_help_topic`. Agents may choose any valid shell strategy (direct edits or agent-authored batch scripts) so long as independent proof, scope, isolation, custody, and egress checks pass.
- **Bounded waits without polling loops (`#2613`)**: Callers supply `CallerWaitPreference { requested_wait_ms, resume_job_id, allow_detach }` to `GovernedJobCoordinator::submit_or_resume`. When a wait window expires before job completion, `WaitOutcome::DetachedStillRunning` returns `implies_failure = false`, `implies_success = false`, and `polling_required = false`; reconnecting with the same `job_id` resumes observation without rerunning work or renewing custody.
- **Voluntary context pruning & range recovery (`#2614`)**: Agents/hosts may drop intermediate logs or switch clients voluntarily via `CanonicalEvidenceStore::record_voluntary_prune` without following a prescribed compaction schedule, and recover exact redacted slices later via `read_range` using `if_none_match_sha256` to avoid re-injecting unchanged output.
- **Piggybacked runtime budgets & fleet lifecycle checks (`#2615`, `#2591`)**: Inspect `RpcResponse.runtime_budget` for elapsed time, effective remaining deadline, lease margin, and reliable host counters (`OptionalCounter::Unknown` when absent) without extra model calls or telemetry. Run `cargo test --test freehand_executable_governance_2612_2615` and `cargo test --test horizon_wave4_federation_supplychain_fleet_delivery w4_2591` to verify the deterministic local-repo fixture (explicitly reporting `actual_host_qualification_claimed = false` and `routine_operator_interventions = 0`).

## Recovery Checkpoint Container Coverage and Pushed-Work Recovery Operations (#2611, #2616)

- **Operating recovery checkpoint container validation (`#2611`)**: Configure permitted containers in `RecoveryCheckpointContainerPolicy::allowlisted_containers` and explicitly list mandatory services in `required_containers` alongside canonical `allowed_bind_mount_roots`. When only a subset of optional allowlisted containers is running, inspect `absent_optional_allowlisted_containers` in `RecoveryCheckpointContainerCoverageReport` (`PartialAllowlistCoverageVerified`) rather than treating stopped optional services as a checkpoint failure; resolve any `UNALLOWLISTED_CONTAINER_RUNNING`, `CONTAINER_MOUNT_UNCONFINED`, `CONTAINER_MOUNT_MISSING`, `REQUIRED_CONTAINERS_NOT_FOUND`, or `NO_RUNNING_ALLOWLISTED_CONTAINERS` blocker before retrying.
- **Recovering pushed branches without pull requests (`#2616`)**: At handoff or recovery, extract exact branch change sets with `extract_git_branch_change_set` (read-only) and call `reconcile_pushed_work` across live task claims, remote heads, accepted base, open/merged PRs, and publication receipts. Treat `IndependentlyActionable` branches as the only candidates for `resume_authorized_publications`; never treat a push banner as validation proof; inspect `blocked_deliveries` (`owner`, `gate_code`, `reason`, `retry_condition`) for any delivery held by stale validation, base movement, active-owner conflict, or a failing gate while independent deliveries proceed; and run post-merge base verification whenever `VerifyPostMergeOnBase` is emitted for an already-merged PR.

## Portable Cross-Platform Toolchains & Deterministic Spec Refresh Operations (#2597, #2598)

- **Authoring cross-platform `repo.pr-readiness.v1` toolchains**: Declare stable package-manager symlinks (such as macOS Homebrew `/opt/homebrew/opt/<pkg>/bin/...` or Linux `/usr/bin:/bin`) under `[proof.repository_contract.executions.<name>.platforms.<target>]` alongside platform-scoped `[...platforms.<target>.environment]` `PATH` entries rather than forcing one shared `PATH` across macOS arm64, macOS x86_64, and Linux. When a host upgrades a symlinked binary (e.g. `brew upgrade`), proof evidence automatically records the new canonical target and executable digest.
- **Triaging `MISSING_REQUIRED_PROOF_ADAPTER` failures**: Read the offending path and `reason=` token directly from the validation blocker (`missing`, `symlink_target_missing`, `inside_checkout`, `not_regular_file`, `not_directory`, `unmeasured_executable`, `ambiguous_shadowed_executable`, `empty_path_entry`) to repair the specific host installation or contract entry without guesswork.
- **Zero-drift cross-platform `specs.refresh` & CI validation**: Running `decapod rpc --op specs.refresh` or `decapod validate --refresh-specs` in a local macOS worktree with untracked/ignored build artifacts produces the exact same `repo_signal_fingerprint` and `spec_input_hash` as Linux CI on a clean clone of the same commit.

## Replaying Git-Backed Governance History and Importing Offline Signed Observations (#2477, #2606)

- **Read-only governance history replay (`#2477`)**: Use `checkpoint_history::replay_governance_history(root, head_ref, trusted_commit, max_commits)` and `observability_projections::project_evidence_ref` (`source_trace`) to inspect immutable Git-linked `.decapod/governance.json` revisions without mutating Git, SQLite, or the working tree. Shallow or grafted clones report `inaccessible` (`shallow_or_grafted = true`) rather than fabricating verification; branches that do not descend from a caller-supplied `trusted_commit` report `diverged_from_trusted = true`; child edits that inherit an unchanged `.decapod/governance.json` without a valid new `Decapod-Checkpoint:` trailer report `unverified` and keep parent executor/task/checkpoint facts scoped to the parent commit.
- **Offline portable signed observation import/export (`#2606`)**: Supply offline Ed25519-signed `PortableObservationEnvelope` JSON payloads (`1.0.0` or `atrib.observation.v1`, `<= 64 KiB`) via `portable_observation::import_portable_observation` or `native_boundary::Boundary::ImportPortableObservation`. Exact original signed bytes are retained content-addressed under `.decapod/data/interop/portable_observations/<sha256>.envelope.json` and exported byte-identically via `export_portable_observation`. Repeated imports of identical bytes are idempotent (`idempotent_replay = true`), while repeated `event_id` values across distinct runs and conflicting outcome claims are surfaced explicitly. Non-disclosable private artifacts are omitted safely via `redacted_artifacts` (digest + reason only) and never written to `.decapod/governance.json`.

## Pre-Commit Working-State Verification and Cross-Session Recovery Operations (#2526)

- **Working-state verification before commit**: After any unstaged edit, `git add`, or `git reset` at unchanged `HEAD`, inspect `decapod observe workspace --format json` and re-run required checks against the exact working state rather than reusing prior receipts. Staged-vs-unstaged (`MM`) splits invalidate prior completion evidence (`repository_state: fail`, never `current`) until re-verified on the current state or restored cleanly.
- **Cross-session uncertain-acknowledgment recovery**: When a mediated operation's acknowledgment is lost, inspect `decapod action status --format json` and independently read back workspace effect state before retrying; single-use admission nonces and atomic reconciliation prevent silent double-crediting or unauthorized foreign-session claims.

## Multi-Agent Contention Recovery and Bounded Shared Context Operations (#2523)

- **Claim contention & lease recovery**: When `decapod todo claim` returns `status = "conflict"`, inspect `result.complementary_candidates` (non-reservation suggestions ordered with disjoint scopes first, scanned within a bounded 32-row window) alongside `result.remediation.complementary_candidates` (`#2048`) and claim an eligible complementary task atomically via `decapod todo claim`, stopping cleanly when no independent work remains rather than spinning indefinitely. Expired leases reclaim with monotonic `lease_generation` increments fencing out stale owners.
- **Shared-invariant verification**: Locally green per-slice checks never authorize publication of a composed candidate that violates a cross-slice invariant; run joint checks and resolve open cross-obligation dependency defects or missing/conflicting dependency observations before claiming readiness.

## Operating the Independent Deterministic Verification Lane & Anneal/Tear Pilots (#2380, #2381, #2382)

- **Zero-impact local-first default**: Repositories without explicit verification-lane configuration experience zero change to `decapod init`, `decapod validate`, CI discovery, or release readiness. `decapod qa verify lane capabilities --json` (and RPC `verify.lane.capabilities`) executes completely offline with live adapter probes (`anneal_pilot::discover_anneal_capability`, `tear_pilot::discover_tear_capability`), performs no tool installation, creates no database on unconfigured repos, and reports `ordinary_validate_impact = "none"` and `grants_validation_or_release_readiness = false`.
- **Running live provider obligations, inspecting evidence, and replaying counterexamples**:
  - Run `decapod qa verify lane run --obligation <obligation.json> --provider-input <provider_input.json> --json` (or RPC `verify.lane.run` with `provider_input`) to execute live Anomaly Tear custody exploration (`tear_custody`, running in disposable `TempDir` SQLite stores with zero mutation to `.decapod/data` or repo checkouts) or ingest/adjudicate a Google Anneal Receipt Schema v3 (`anneal_receipt_v3`), persisting canonical `VerificationEvidenceRecord` entries into `.decapod/data/decapod.db` (`events::VERIFICATION`).
  - Inspect persisted records and live drift applicability with `decapod qa verify lane inspect [--evidence-id <id>] [--provider anneal|tear] [--context <current_context.json>] --json` (or RPC `verify.lane.inspect`).
  - Deterministically reproduce persisted Tear `tpbt1_decapod_` counterexamples in a fresh isolated disposable store with `decapod qa verify lane replay --evidence-id <id> --json` (or RPC `verify.lane.replay`).
- **Host/pilot qualification boundaries & verification commands**: Google Anneal remains `advisory_experimental_only` on non-`x86_64-unknown-linux-gnu` hosts (`aarch64-apple-darwin` fails closed honestly without fabricating live Lean runs; synthetic qualification exercises `#1907`'s `CapacityAccountingState::conservation_holds`). Anomaly Tear CLI external binary discovery probes only an explicit pinned path or `PATH` for `tear 0.3.1` with zero auto-download, while in-process Ring 3 custody exploration runs cleanly via `cargo test --lib deterministic_verification`, `cargo test --lib anneal_pilot`, `cargo test --lib tear_pilot`, `cargo test --lib proof::tests`, `cargo test --lib verify::tests`, `cargo test --lib interop::tests`, and `cargo test --test concurrency_state_machine_2174`.

## Zero-Write Read-Only Observation Over Live WAL Repositories (#2247)

- **Safe inspection on cold, warm, and active-WAL Local checkouts**: Running `decapod observe <subcommand>`, `decapod rpc --op observe.*`, `decapod rpc --stdin` (or loopback HTTP observation RPCs), or `execute_library_rpc("observe.*")` never creates `.decapod/data/`, runs repository migrations, mutates `decapod.db-shm` reader-mark bytes, creates `decapod.db.lock`, prunes worktree config, updates agent presence, or appends `.decapod/data/traces.jsonl`. Live uncheckpointed WAL commits are read from an ephemeral private temp snapshot copy (`TempDir`) that is removed automatically when the query completes.

## Recovering Managed Spec Projection Conflicts After an Accepted Merge (#2108)

**Coordinating concurrent changes (#2754)**

Choose a landing order before final validation and include version-only PRs.
For each candidate, compare the remote target with its recorded base and
check the usable task and session horizon. A changed target invalidates prior
readiness even when no authored file overlaps. After a release, use the
matching controller for `decapod govern project-check --refresh-specs`.
Review and checkpoint the resulting material before full validation. Confirm
the accepted tree before advancing to the next [contribution](../../../CONTRIBUTING.md#landing-concurrent-pull-requests).

For the offline batch exercise, follow `docs/studies/batch-admission.md`.
Stop issuing leases before draining. On acknowledgement loss, reconcile the
durable record against the accepted ancestry and tree before retrying. Leave
withdrawn or changed tips open. A competing release invalidates aggregate
proof even if every contributor branch stayed fixed.

- **Preview before mutating**: Inside a claimed isolated worktree, run `decapod workspace reconcile --dry-run --json` (or RPC `workspace.reconcile` with `{"dry_run": true}`) after fetching the updated accepted base. Preview leaves Git objects, the index, and the working tree untouched and classifies every conflicting path by family (`managed_spec_projection`, `authored_spec_review`, `managed_spec_manifest`, `governance_lineage`, `reviewed_configuration`, `source_conflict`).
- **Deterministic projection-only recovery**: When preview reports `status = "recoverable_projection_only"`, run `decapod workspace reconcile --apply --commit --json` (or omit `--commit` to inspect staged changes with `MERGE_HEAD` active before recording a checkpoint and committing). Recovery replays `governance_document::reconcile_merge` and `project_specs::refresh_specs_from_codebase`, retains both branches' authored prose and signed parent commits, reports each step in `completed_steps` (and failed-step context if interrupted by contention), and surfaces any post-merge `STALE_SPEC_REVIEW` / `SPEC_REVIEW_REQUIRED` obligation.
- **Post-reconciliation completion**: Re-review affected canonical specs against the current merged bytes via `decapod govern plan review-spec`, record a checkpoint and commit `.decapod/governance.json`, and run `decapod validate` against the exact new candidate head and accepted base before publication. When preview reports `manual_resolution_required` or `RECONCILE_BASE_ADVANCED`, resolve overlapping authored text, reviewed configuration drift, or source conflicts explicitly and re-preview.

## Renewing Hosted Leases Safely Without Unbound Cloud Calls (#2336)

- **Bind workspace custody before renewing or heartbeating**: In `[repo].backend = "cloud"` repositories, run `decapod workspace ensure` to establish a machine-scoped local custody record before calling `decapod todo renew [--heartbeat]`. Renewing or heartbeating without a matching local custody binding immediately fails closed with `CLOUD_CUSTODY_UNBOUND` before contacting Cloud, constructing a hosted task store, or creating `.decapod/data/decapod.db`.
- **Reproducing the boundary check**: Run `cargo test --locked --test cloud_cli_boundary -- --test-threads=1` to verify deterministic `CLOUD_CUSTODY_UNBOUND` rejection for unbound and mismatched renewals/heartbeats alongside live Cloud authentication enforcement when a compatible binding is present.

## Completing Cloud Authenticator Setup and Resuming Operations (#2042)

- **Interactive setup (`decapod init` / `decapod cloud login`)**: When a first-time GitHub-signed-in Cloud user hits `mfa_step_up_required` after OAuth on an authorized repository, `bootstrap_cloud_session_interactive` displays and opens the clean first-party browser handoff URL (`https://decapodlabs.ai/signup/?step=mfa&repo=<org>%2F<repo>`) without printing setup keys or QR codes, then polls within the same setup flow until the refreshed AAL2 session enrolls a DPoP device key and confirms repository read access with zero local SQLite files.
- **Agent-triggered config-first and admin-first flows**: When `decapod todo add` or `decapod cloud <admin>` receives `mfa_step_up_required`, agents share only the validated `authorization_url` with the human, wait for browser MFA completion, run `decapod cloud login --format json` to refresh the saved session to AAL2, and repeat the exact original operation (`--operation-id <id>` for `todo add`, or the original admin command).
- **Interactive masked 6-digit verification**: Where a terminal accepts a 6-digit MFA code (`cloud_mfa::run_interactive_mfa_step_up`), typed digits echo only as `*`, rejected or expired codes keep the prompt open, expired or unapplied challenges require explicit `'r'` retry to allocate a fresh challenge, and uncertain verification outcomes reconcile live state before any replay.

## Bounded Single-Candidate Workspace GC Deferral and Safe Retry (#2281)

- **Truthful overrun reporting & deferral**: When bounded `workspace_gc::reconcile_bounded` (default `1,500 ms` wall-clock budget) or `decapod workspace gc` with `max_wall_clock` runs out of planning budget on a slow candidate (including a single standalone clone or scratch directory), the controller preserves the candidate on disk and in the ledger, reports `budget_exhausted: true` with `remaining_candidates >= 1` and zero partial reclaimed bytes, and leaves the candidate recoverable on the next pass without advancing past it.
- **Retry & unbounded operator reclamation**: Operators encountering repeated bounded deferral on a very large repository or slow forge response can run an explicit unbounded `decapod workspace gc --dry-run --json` followed by `decapod workspace gc --apply` (which retains full identity, merge authentication, custody, uniqueness, and cleanup effect-receipt verification). Note that cooperative byte traversal checks the deadline between directory entries, so an individual blocking filesystem call or already-admitted cleanup removal may still complete past the planning deadline while reporting `budget_exhausted: true`.

## Recovering Unrecorded Proof Observations Without Rerunning Commands (#2196)

- **Distinguish persistence failure from test failure**: When `decapod govern proof run` exits with `PROOF_OBSERVATION_UNRECORDED`, inspect the emitted `execution_verdict`, `operation_id`, `journal_event_id`, and `persistence_failure_kind` before taking action. Stale prior `proof_events` passes are automatically blocked from satisfying `govern health inspect|get` or `obligation verify` while an unreconciled execution remains in the canonical `verification` journal.
- **Reconcile durably after clearing storage/policy faults**: Resolve the underlying SQLite lock, IO, or policy condition and run `decapod govern proof reconcile` (optionally scoped with `--operation-id <ID>`). Reconciliation replays the exact original execution observation, timestamp, actor, candidate commit, and proof definition digest into `proof_events` + `events(assurance)` with independent readback and zero command re-execution. Re-running `reconcile` is idempotent (`already_recorded`), while conflicting payloads fail closed (`PROOF_OBSERVATION_CONFLICT`).
- **Cloud & ancillary projection boundaries**: Under `[repo].backend = "cloud"`, local `govern proof run|reconcile` refuse with `CLOUD_BACKEND_UNAVAILABLE` without touching local SQLite; hosted Cloud `CLOUD_OUTCOME_UNKNOWN` captures reconcile via read-only `get_operation` rather than blind write replay. If `govern health get` emits a `HEALTH_CACHE_PROJECTION_DEGRADED` warning, authoritative `proof_events` and obligation readiness remain unaffected.

## Inspecting Bounded Evidence References and Historical Revisions (#2127)

- **Compact handle discovery & bounded readback**: Agents and verifiers run `decapod observe evidence-ref --format json` (or `decapod rpc --op observe.evidence_ref --params '{}'`) to list compact logical handles (`EvidenceRefHandle`) before resolving individual evidence IDs with `--kind <kind> --subject-id <id> [--max-bytes <n>] [--include-excerpt]`. Responses stay strictly read-only (`PRAGMA query_only = ON`, `GIT_OPTIONAL_LOCKS=0`), preserve byte-identity on `.decapod/data/decapod.db` / `-wal` / `-shm`, redact tokens/paths, and never treat a reference, listing, or `response_digest` as authority or proof.
- **Historical accepted-branch inspection**: Run `decapod observe evidence-ref --kind historical_revision --subject-id <commit-or-branch> [--expected-ref master] [--revision <pinned-sha>]` without requiring an active task or worktree to inspect immutable commit/tree identity, predecessor governance diffs (`governance_unchanged_from_predecessor`), ref advancement (`REF_ADVANCED_SUPERSEDED`), and rewritten refs (`REWRITTEN_REF_DETECTED`). Cloud/remote URIs and hosted transports report explicit `unsupported` (`cloud_support = "specified_pending_hosted_parity"`) rather than fabricating hosted parity.

## Upgrading and Operating Indexed Canonical Proof-History Evaluation (#2195)

- **Upgrading retained Local stores**: Migration `health.proof_events.claim_index.v001` (`sequence = 1400`) creates `idx_proof_events_claim_id ON proof_events(claim_id)` transactionally and idempotently during standard `decapod` startup migration without rewriting or dropping retained `proof_events`. If a pre-existing index named `idx_proof_events_claim_id` has the wrong key, uniqueness, or partial predicate, migration fails closed with `HEALTH_PROOF_INDEX_INVALID` and rolls back cleanly; drop the custom conflicting index and rerun migration.
- **Interpreting bounded read-only health inspection**: `decapod govern health inspect --id <id>` and `decapod govern health list [--after <id>] [--kind <kind>] [--limit <1..64>]` run strictly read-only (`AccessMode::ReadOnly`) in one SQLite snapshot using `idx_proof_events_claim_id` without temp B-tree sorts or `health_cache` writes. Always inspect `coverage.status` (`exact_complete` vs `partial_bounded_limit`), `coverage.history_complete`, and page-level `coverage.is_global_total`: claims exceeding `4096` proof events report `ASSERTED` (`PROOF_HISTORY_LIMIT`) instead of evaluating partial history. Hosted Postgres/Dactyl index parity is coordinated separately outside Local SQLite.

## Inspecting Claim Health Read-Only via CLI and RPC (#2194)

- **Machine-native read-only inspection**: Run `decapod govern health inspect --id <id> [--scope <scope>]` / `decapod rpc --op health.inspect --params '{"id":"<id>"}'` or `decapod govern health list [--after <id>] [--kind <kind>] [--state <state>] [--subject <subject>] [--scope <scope>] [--limit <1..=64>]` / `decapod rpc --op health.list --params '{...}'` to evaluate current proof-derived claim health inside one read-only SQLite snapshot without touching `health_cache`, creating tables, or acquiring write custody.
- **Interpreting inspection vs readiness**: A `STALE`, `CONTRADICTED`, or `ASSERTED` result exits `0` (RPC `success: true`, `inspection_status: "ok"`) with `verified: false` and `authoritative_readiness: false`; valid inspection data never substitutes for `decapod validate` or publication approval. Follow `next_after` when `truncated: true` (including `scan_limited: true` under `--state` filtering) to paginate deterministically without context flooding.

## Running Unattended Headless Governance & Cold Escalation Resume (#2271)

- **Headless invocation**: Pass global `--headless` (or `DECAPOD_HEADLESS=1`) with non-TTY stdio (`Stdio::null()` or piped `--stdin`) when running unattended workers, cron passes, or external orchestrators. Interactive TTY prompts and browser opens are disabled, and reflection/escalation outputs are forced to structured JSON.
- **Handling exit code `42` (`decapod.headless-escalation.v1`)**: Treat exit code `42` from headless `decapod govern plan reflect`, `decapod infer orientation --reflection`, or `decapod rpc --op mentor.obligations` as a typed `human_decision` or `blocked` escalation (distinct from generic error `1` and success `0`). Surface only `subject`, `required_authority`, `human_action_required`, and immutable `decision_id` to the external human decision interface (guaranteed `contains_cli_admin_noise: false`, zero Decapod CLI commands or env var handoffs) and retain `resume_handle`.
- **Cold-process status & resumption**: In a fresh worker process, run `decapod --headless govern plan reflect --status --task-id <id>` to verify `state` (`pending`, `resolved`, `blocked`, `stale`, `unavailable`) and `authority_arrived` / `resume_ready` without mutating repository state. Once independent authority arrives (`resume_ready: true`), submit the continuation request carrying `resume_handle.expected_token` and `resume_handle.plan_ref` evidence to transition cleanly to `proceed` (exit `0`).

## Selective Core & CLI CI Shard Inventory (`#1672`)

- **Complete `//:core_tests` selector closure & Bazel target contract**: Any change to `tests/datastore_contract.rs`, `tests/core/core.rs`, the durability/fencing/compaction/workload suites (`1934`–`1938`), `docs/datastore-v2/logical_contract_v1.json`, `docs/encoding-compatibility.md`, or `tests/fixtures/migration/` triggers `core_full` across `selective-core-1..3` and executes `//:core_tests` inside `selective-core-2`. In `.config/build/decapod.BUILD.bzl`, `rust_test(name = "core_tests")` explicitly sets `crate_root = "tests/core/core.rs"`, `timeout = "long"`, `tags = ["exclusive"]`, `env = {"RUST_TEST_THREADS": "1"}`, and `data = ["//:decapod"] + native.glob(["tests/fixtures/migration/**"])`, its CLI-spawning suites (`tests/core/core.rs`, `tests/crash_durability_1934.rs`, `tests/datastore_encoding_compat_1937.rs`, `tests/lease_fencing_consistency_1935.rs`) resolve the `decapod` binary CWD-independently via `RUNFILES_DIR` / `current_exe()` / canonicalized `CARGO_BIN_EXE_decapod`, and `tests/crash_durability_1934.rs` sets `DECAPOD_CLAIM_AUTORUN=0` (matching `tests/lease_fencing_consistency_1935.rs`) so local worktree fixtures do not initialize rootless `containers/storage` overlay trees owned by foreign subuids inside `build_lifecycle` scratch directories.
- **Balanced 3-way core and CLI shard partitioning**: `selective-core-1` runs `validate_termination`, `group_broker`, and `group_broker_strict`; `selective-core-2` runs `workspace_interlock`, `spec_workspace_ownership`, `workspace_prune_regression`, `hermes_governance_substrate`, and `core_tests`; `selective-core-3` runs `todo_enforcement`, `workunit_cli`, `context_capsule_cli`, and `interop_conformance`. `selective-cli-1` runs `cli_contract_enforcement`, `entrypoint_correctness`, and `infer_precision`; `selective-cli-2` runs `entrypoint_validation_contracts`, `init_ci_scaffolding`, and `init_config_behavior`; `selective-cli-3` runs `cli_contracts`, `effective_grant_cli_contracts`, `consumer_readiness`, and `sqlite_maintenance`.

## Attaching & Detaching Externally Provisioned Worktrees via RPC and Native Boundary (#2270)

- **RPC / Interop negotiation**: External orchestrators discover `rpc:workspace.attach` and `rpc:workspace.detach` via `decapod rpc --op interop.manifest`, verify zero guard drift via `interop.drift.check`, and bind/release custody via `decapod rpc --op workspace.attach --params '{"task_id":"<id>","external_ref":"<ref>"}'` and `decapod rpc --op workspace.detach --params '{}'`.
- **Cooperative native boundary**: Hosts using `decapod.native-boundary.v1` invoke `decapod infer boundary --input <json>` with `boundary.kind = "workspace_attach"` or `"workspace_detach"`. Detach releases custody without deleting or mutating external worktree files and fails closed on Decapod-managed worktrees.

## Operating Forge-Agnostic Validation and Self-Hosted Proof Carriers (#2272)

- **Self-hosted forge readiness (Forgejo, Gitea, GitLab, bare SSH Git)**: Declare `[proof.carrier]` (`schema = "decapod.proof-carrier.v1"`, `forge`, `executor`, and `[proof.carrier.git_acceptance]`) alongside `[proof.required_profile]` (`repo.pr-readiness.v1`) and `[proof.repository_contract]` on the accepted base branch. Running plain `decapod validate --format json` establishes `publication_ready = true` under honest `delivery_tier = "git_published"` (`forge_admitted = false`) without requiring `gh`, GitHub Actions, or Buildkite, and writes `git-acceptance.json` (plus `carrier-container.json` or `carrier-proof-verified.json`) into the private evidence directory.
- **External runner proof supply**: For `forgejo_actions`, `gitea_actions`, `gitlab_ci`, or `custom_runner` carriers, supply the runner's Ed25519-signed `CarrierProofEnvelope` from a path strictly outside the repository checkout via `--carrier-proof <FILE>`, `DECAPOD_CARRIER_PROOF_PATH`, or an accepted external `attestation_file`. Inside Forgejo Actions (`FORGEJO_ACTIONS=true`), Gitea Actions (`GITEA_ACTIONS=true`), or GitLab CI (`GITLAB_CI=true`), `decapod validate` runs bounded `ci_local` checks (`publication_ready = false`) rather than self-certifying publication readiness.

## Selecting Context Projection Tiers for Small-Window and Native Runtimes (#2274)

- **Compact orientation (`tier: "minimal"`)**: Constrained-context models and native host runtimes call `decapod rpc --op context.resolve --params '{"tier":"minimal","task_id":"<id>","query":"<topic>","host_administered_duties":["session_lifecycle","workspace_isolation"]}'` (and optionally `"limit": 0`) to cut serialized JSON envelope size by more than 50% while retaining accepted intent, proof hooks, constraints, knowledge, authority, mandates, and security orientation.
- **On-demand expansion**: When a turn needs full living spec prose or broader constitutional doctrine, follow the returned `drill_down_ops` (`context.resolve` with `"tier":"standard"` / `"tier":"full"`, or `context.capsule.query`).

## Recovering From Conditional Revision Conflicts (`REVISION_CONFLICT`, #2126)

- **Observation-bound writes & safe reconciliation**: Pass `--expected-revision <N>` on `decapod todo {edit,comment,done,archive}` (or `expected_revision` on RPC `todo.done`) and `--expected-supersedes-id <ID>` on `decapod data knowledge add` (or `store.upsert`) whenever an operation depends on previously read state. On `REVISION_CONFLICT` (`resource_id`, `expected_revision`, `observed_revision`), zero state is mutated and no conflicting event is appended; re-read authoritative state (`decapod todo get --id <id>` / `todo.list` or `decapod data knowledge search|show` / `store.query`), verify the change still applies, and retry against the newly observed revision.
- **Lost acknowledgements & Cloud boundary**: Pair conditional CLI writes with a stable `DECAPOD_GROUP_BROKER_REQUEST_ID` so lost-ack retries with the exact same payload return the original committed outcome idempotently without re-applying the mutation, while changed payloads fail closed (`BROKER_DEDUPE_PAYLOAD_MISMATCH`). Unvalidated Cloud `todo done --expected-revision` is explicitly refused (`CLOUD_CONDITIONAL_REVISION_UNSUPPORTED`); use `--validated` for remote custody-fenced revision binding.

## Handling Local Datastore Contention on Execution Checks, Grants & Post-CI Claim Readback (#2340)

- **Diagnose and retry safely**: When concurrent Local agents hold an exclusive SQLite transaction beyond `2000ms`, `decapod govern plan check-execute`, `decapod govern plan approve`, `decapod govern policy grant`, `decapod todo work-claim`, and `decapod workspace publish` refuse without mutating state and return typed `LOCAL_STORE_READ_CONTENTION`, `AUTHORING_READ_CONTENTION`, or `local_store_contention` (`decision: "unproven"`). Wait for the concurrent transaction to clear and replay the exact readback (`decapod todo work-claim --id <id> --format json`, `decapod govern policy grant ...`, or `decapod govern plan check-execute --todo-id <id> --format json`).
- **Verify active claim and exact HEAD before publication**: Continued publication attempts after contention re-check the live Local claim and exact candidate `HEAD` before admitting any push or PR mutation.

## Inspecting Advisory Actor Autonomy Safely (#2193)

- **Read-only local evaluation & Cloud boundary**: `decapod govern health autonomy --id <actor>` inspects `.decapod/data/decapod.db` strictly read-only (`AccessMode::ReadOnly`), never mutating database files or initializing tables, and returns `advisory_only: true` / `authoritative_grant: false`. Unattributed proofs, self-asserted proofs, revoked proofs, expired proofs, and other actors' successes remain excluded (`HEALTH_ACTOR_EVIDENCE_UNQUALIFIED`). Cloud repositories fail closed with `HEALTH_AUTONOMY_CLOUD_UNSUPPORTED`.

## Managing Workspace Storage, Post-Merge GC, Dactyl 0.24.0 Cleanup Drivers, and Legacy Backfill (#2034, #2035)

- **Inspect physical storage & amplification**: Run `decapod workspace storage --json` (or RPC `workspace.storage`) to inspect allocated physical bytes (`blocks * 512`), apparent vs shared/COW bytes, hardlink deduplication, and all nine #2035 categories without modifying repository state.
- **Inspect and apply post-merge reclamation**: Run `decapod workspace gc --dry-run --json --legacy-plan` to preview eligible merged workspaces, finished `BuildScratch` directories, preserved safety-gated workspaces, and pre-receipt `LegacyUnverified` directories with operator review steps (no receipts are forged). Run `decapod workspace gc --apply --include-scratch [--before YYYY-MM-DD]` to execute verified reclamation with digest-bound Dactyl `0.24.0` `CleanupEffectReceipt` records and Propodus `#299` Cloud custody reconciliation.
- **Bounded daemonless maintenance & capacity refusal triage (`#2319`)**: Ordinary lifecycle calls (`todo done|archive|claim`, `workspace ensure`, `agent.init`, `validate`, container exit, and capacity-pressured admission) execute bounded, debounced `workspace_gc::reconcile_bounded` synchronously within wall-clock budgets, preventing 120s timeout storms on 150+ workspaces while preserving `.decapod/data/decapod.db` (plus active WAL/SHM) in Local mode and never creating shadow SQLite files in Cloud mode. When `admit_new_workspace` refuses admission after bounded GC, inspect `gc_outcome` and `retry_disposition` in the refusal error or `diagnostics=` JSON: `retry_after_gc_budget_exhausted`, `retry_after_gc_error`, `retry_after_gc_debounced`, and `retry_after_partial_reclamation` indicate recoverable admission via retry or `decapod workspace prune`, whereas `manual_action_required` with `gc_outcome=no_eligible_work` and `gc_skipped_reasons` indicates genuinely live/protected workspaces that require merging, completion, or policy adjustment.

## Linked workspace capacity

Local linked checkout admission uses the task resolved from the assigned
authoring scope as its workstream key. Newly registered checkouts carry that
same key, so subsequent allocations for the task account for existing physical
checkout bytes. Existing resources with no authenticated workstream association
have no task attribution. Cloud and standalone container allocation use their
existing custody entry points.

## Building and Auditing Documentation (`#1977`, `#1978`, `#1995`)

- **Local preview build & static discovery verification**: Run `mdbook build docs/book -d /tmp/decapod-book-preview && python3 assets/tools/docs_seo.py /tmp/decapod-book-preview` (using native arm64 `mdbook 0.4.40` on Apple Silicon) to verify 31 public rendered HTML pages, versioned `src/custom.css?v=20261128-docs-ia`, self-hosted `fonts/Geist*.woff2`, `sitemap.xml`, `llms.txt`, and canonical/JSON-LD tags without polluting the Git working tree.
- **Alignment & headless browser readability audit**: Run `cargo test --test doc_alignment` (`5/5` passing) and audit served preview HTML in headless Chrome CDP across `index.html`, `quickstart.html`, `concepts/proof.html`, `reference/cli.html`, and `reference/errors.html` in `light`, `rust`, `navy`, `coal`, and `ayu` at `320px`, `390px`, `768px`, `1024px`, `1180px`, `1240px`, and `1440px` plus `1.25×` enlarged text (`0` failures, `0` console/page JS errors including `book.js:635` scroll-to-top), verifying zero `.decapod-sidebar-mobile-links`, vertical `ul.decapod-rail-list` right-rail & inline TOC rows with `aria-current="location"` synchronized on scroll & fragment jumps, `>= 4.5:1` contrast (prose, links, tables, buttons, `pre > code`, `.hljs-*`), zero sticky-header overlap, `>= 16px` body and `>= 14px` UI typography, zero horizontal overflow, working success and forced-failure `aria-live="polite"` feedback on `#decapod-copy-agent-btn` and `.clip-button`, working `⌘K` search, and zero third-party font requests.
- **Clean-environment Quickstart verification (`decapod v0.169.4`, `2026-11-27`)**: Exercised on Apple Silicon macOS with official `decapod` (`0.169.4`, SHA-256 `09da623e4eab7c7832d88283b87fb67810b826b4f123193a5cbb296ebe11841f`, `cargo-binstall 1.25.3`, `rustc 1.99.1`, `Python 3.9.6`) in an isolated temp repo (commit `5b5ab5e` -> `decapod init with ... --proof-command "unit=python3 -m unittest"` -> `eval` allow -> `session acquire` -> `todo claim` `bugs_01m8g2j7g1nh4mxn` -> `workspace ensure` -> fix `backoff.py` & `python3 -m unittest` OK -> `specs.refresh` & `checkpoint` `b1746c5` -> `govern plan approve` `66b667d` -> `decapod validate`: `194` Four Invariants gates passed, fail-closed `1` issue `READINESS_PROFILE_REQUIRED` until `[proof.required_profile]` is explicitly reviewed).

## Harness installation, native TS addon builds, and 3-arm study telemetry (#875, #1277, #1095, #880)

- **Install or remove harness discovery & hooks cleanly**: Run `decapod integration harness install --harness <id> --executable <path>` (or `--all`) inside a repository root to write conflict-safe MCP configs, `SKILL.md`, and Claude/OpenCode hooks; run `decapod integration harness remove --all` to strip Decapod-managed entries while preserving unrelated user configs.
- **Build & benchmark the native TypeScript binding**: From `bindings/typescript`, run `npm run build:native` (compiling `bindings/typescript/native` into `bindings/typescript/native/decapod.<platform>-<arch>.node`), followed by `npm test` and `npm run bench`. Without the `.node` binary built, `DecapodClient` stays transparently on `cli_process`.
- **Reproduce redacted outcome comparison & local telemetry**: Run `decapod trace flight-recorder compare --input docs/research/host-outcome-pilot/sec12-antigravity-input.json` (or `decapod observe telemetry --format json`) without ever committing raw JSONL transcripts or fabricating unreviewed human-attention metrics.

## Kernel workload baseline & scaling thresholds (`docs/kernel-workload-baseline.md`, `#1938`, `#1095`)

- **Reproducing kernel workload benchmarks**: Run `cargo test --offline --test kernel_workload_1938 -- --nocapture` to execute the deterministic fixed-seed `small`/`medium`/`large` skewed workloads and inspect the emitted `KERNEL_WORKLOAD_1938_REPORT` JSON.
- **Scaling activation criteria**: Remain on single local SQLite (`storage_format_version = 2`) until `decapod observe telemetry` / `collect_workspace_diagnostic_telemetry` crosses reviewed thresholds (`claim/renew p99 > 1,500 ms` across >= 8 workers or `wal_sidecar_bytes > 16 MiB` -> passive WAL checkpointing & heartbeat coalescing; `main_db_bytes > 128 MiB` or `events > 100k`/stream -> subject archival rotation; > 16 concurrent multi-host agents or `lock_wait p99 > 2,000 ms` -> `backend = "cloud"` via Propodus `#230` / Dactyl `#144`).

## Cloud parity inspection and offline constitution overlay management (#1895, #877)

- **Parity matrix inspection (`#1895`)**: Operators and tools run `decapod capabilities parity [--dir <PATH>] [--format text|json]` or RPC `interop.cloud_parity` to inspect the logical operation support matrix, unsupported Cloud actions, and placement opacity invariants without initializing local SQLite.
- **Organization overlay lifecycle (`#877`)**: Repositories configure an organization overlay under `[context.organization_overlay]` in `.decapod/config.toml` or cache a verified signed bundle for offline use via `decapod constitution overlay import <PATH>` (persisting `.decapod/managed/organization-overlay.json`). `decapod constitution overlay status` inspects trust (`OverlayTrustState`) and freshness (`OverlayFreshnessState`), `verify` validates digests, signatures, staleness, and override conflicts fail-closed, and `clear` removes the imported cache.

## Operating Decapod Cloud orgs, members, invites, identity, and billing (#1896, #1836, #1835, #1877)

- **Inspect organization admin vs paid seat access (`decapod cloud orgs`, `cloud.orgs`)**: Run `decapod cloud orgs [--format json]` after `decapod cloud login` to inspect verified organizations (`cloud_org_id`, `admin`, `paid_repo_count`, `paid_repo_seat_assigned`). An admin without an assigned paid repository seat cannot read/write hosted repo data until assigning a seat via `decapod cloud members assign --project-id <id> --slot <n>`.
- **Handle AAL2 MFA step-up and post-send uncertainty cleanly**: On `mfa_step_up_required` (`status: "mfa_required"`), complete browser AAL2 MFA verification before retrying privileged `members`, `invites`, `identity`, or `billing portal` mutations. On `outcome_unknown` (`status: "outcome_unknown"`), never blindly replay the mutation; run read-only `decapod cloud orgs`, `decapod cloud members list`, or `decapod cloud invites list` to inspect live server state first.
- **Pipe one-time invite and link secrets strictly over stdin**: Supply `invitation_secret` to `decapod cloud invites accept --invitation-id <uuid> --secret-stdin` or `stepup_secret` to `decapod cloud identity confirm-link --intent-id <uuid> --secret-stdin` exclusively over piped stdin (`printf '%s\n' "$SECRET" | decapod ... --secret-stdin`), or via `decapod rpc --stdin`. CLI secret flags and RPC `--params` argv secrets are rejected.
- **Inspect billing portal & live spend caps (`decapod cloud billing`)**: `decapod cloud billing portal [--organization-id <id>]` returns a verified `https://` billing portal URL (`http://`, embedded userinfo, fragments, and credential query parameters are rejected). `decapod cloud billing limits [--project-id <id>]` and `decapod cloud status --live` surface live `spend_cap_status` and trigger `spend_cap_warning = true` for `"overage_cap_exhausted"` alongside `"warning"`, `"exhausted"`, and `"cap_reached"`.

## Inspecting composed capability contracts & offline usability (#1906)

- **Inspect current repo contract & offline posture**: Run `decapod capabilities contracts [--dir <path>] [--format text|json]` (or RPC `interop.capability_contracts`) to check composed capability status without mutating state or requiring Cloud credentials. Local offline repositories remain `local_offline_usable = true` and unaffected when no Cloud binding is configured.
- **Execute multi-repository compatibility fixture**: Run `decapod capabilities contracts --fixture --format json` (or RPC `interop.capability_contracts` with `{"fixture": true}`) to reproduce deterministic negative and repaired traces across all `#1906` falsifiers (`Decapod -> Dactyl -> Propodus`).
- **Validate candidate contract overrides**: When `.decapod/contracts/capability_contract.json` is present, `decapod validate` runs `validate_composed_capability_contract` and rejects drift (`CAPABILITY_CONTRACT_DRIFT`) before admission.

## Cloud Wave 2 spend-cap inspection, device lifecycle, and hosted workspace recovery (#1836, #1835, #1886)

- **Spend-cap & quota diagnostics**: Use `decapod cloud status --live` to inspect
  authenticated `resource_limits` and `spend_cap_status` / `spend_cap_warning`
  for the active project. `quota_exceeded`, `overage_cap_exhausted`, and
  `provider_disabled` responses preserve local task state and instruct operators
  to resolve plan quotas, spend caps, or sign-in providers in Cloud Admin.
- **Device custody inventory & revocation**: Use `decapod cloud devices [--live]`
  to inspect enrolled local device key metadata (`jkt`, optional `device_key_id`,
  keystore backend, OS keychain availability, and deprecation/sunset warnings).
  Use `decapod cloud revoke` with `--session-logout` (DPoP-signed logout),
  `--device-id <id>`, `--all`, or `--local-only` (offline credential wipe).
- **Hosted workspace recovery**: In `backend = "cloud"` repositories, repeated
  `decapod workspace ensure` reconciles uncertain `custody_bind` acks via
  read-only `get_operation` rather than duplicating leases, and `decapod validate`
  refuses revoked, task-revision-drifted, or expired hosted custody receipts with
  `CLOUD_CUSTODY_RECEIPT_INVALID` without probing local SQLite.

## Inspecting native validation completion

## Operations Overview

Decapod runs on demand as a versioned CLI or structured RPC process. The agent
operates it throughout a task; no daemon owns the task after an invocation exits.
The repository retains intent, custody, specifications and evidence so another
agent or reviewer can continue without the original conversation.

## Human setup and agent responsibility

The human starts in the project with Homebrew (or alternatively Cargo `cargo binstall decapod` / `cargo install decapod --locked`, or Nix `nix profile install github:DecapodLabs/decapod`):

```sh
brew install decapodlabs/tap/decapod && decapod init
```

Then they use their coding agent normally. The agent owns orientation, task
coordination, workspace use, specification authoring, proof collection, supported
recovery and governed publication. The human supplies intent, reviews meaningful
outcomes and resolves decisions the agent cannot safely make.

The commands below describe agent operations and exceptional maintenance. They
are not a manual workflow the human must run for every task. Agents obtain current
syntax and preconditions from `decapod docs ingest`; they must not guess arguments
or invent unavailable capabilities.

## Atomic task completion and custody

Task completion in `src/decapod/core/todo.rs::update_status` checks dependency
readiness and exclusive-lease proof under the same transaction as the revision
compare-and-swap and event append. The public mutation, CLI and worker loop share
this boundary. A precheck outside the transaction is not completion authority.

Validated completion prepares real verification through
`src/decapod/plugins/verify.rs::prepare_verified_completion` before committing
`done`. The opaque prepared result binds the observed task revision, verification
epoch and captured artifacts. The final transaction rechecks that material and
commits the transition, passing verification record and events together. Failed
capture attempts remain durable history. The worker loop must keep the task
incomplete and skip automatic archiving when proof fails.

`todo release` compares the caller with the current assignee before clearing
local custody. Unclaimed retries are idempotent. Cache invalidation preserves the
stored task status rather than reporting a completed or archived task as open.
These are cooperative kernel boundaries over the existing SQLite/Dactyl path;
arbitrary database writes and actor impersonation remain outside the guarantee.

## The working lifecycle

1. Evaluate the incoming prompt with `decapod eval`. A nonzero exit or blocked
   result stops work for human review.
2. Load the agent contract and relevant constitution guidance before committing
   to a design. Read project configuration and overrides; expose unresolved
   intent, scope, boundary and proof questions.
3. Acquire the local session, initialize the agent and establish task ownership.
   Claim the task before creating its managed workspace, using a branch name
   containing the full task ID. Enter the exact `worktree_path` returned by
   `workspace ensure`, then run `infer orientation --task-id <task-id>` there
   before implementation. The orientation guard requires an isolated worktree;
   workspace creation establishes that prerequisite but does not waive orientation,
   task custody or proof requirements. Preserve the root checkout.
4. Record the accepted interpretation, scope, assumptions, falsifiable claims
   and planned checks through Decapod. Author living-spec prose as understanding
   changes. Record inspected and changed files, actions and evidence at durable
   work boundaries.
5. Checkpoint the staged material and governance before committing. Refresh
   supported generated projections through `rpc --op specs.refresh` or
   `validate --refresh-specs`; review the result.
6. Complete validation on the exact candidate and accepted target. Repair
   recoverable failures on the same work branch and revalidate. Escalate decision
   gates, unavailable access and unsupported recovery with the exact blocker.
7. Create the PR only after full readiness succeeds. Preserve proof and complete
   the task through the governed lifecycle. A completion statement alone is
   insufficient.

`src/decapod/core/assets.rs` supplies both the universal AGENTS entrypoint and
host-specific initialization templates. They must order task claim, workspace
creation, directory change and task orientation consistently. The generated
entrypoint ordering assertion and `tests/activation_conformance.rs` cover that
sequence, with the latter executing task orientation from the actual returned
worktree before fixture implementation. The book quickstart describes the same
order. Historical release-template fixtures retain their original bytes and do
not define current initialization behavior.

A task can span many sessions and invocations. Prompt and conversation context
remain valid inside an isolated workspace. `TODO_PROJECTION_MISSING` requires
coordination recovery and a durable discrepancy record; it neither erases clear
intent nor establishes permission to proceed without ownership.

## Durable state and continuity

`.decapod/governance.json` is the tracked plan, trajectory, claims, validation and
checkpoint document. `.decapod/managed/specs/` contains the agent's reviewable
interpretation. Project configuration and overrides supply local policy.
Canonical local events and projections live in `.decapod/data/decapod.db` and are
accessed through Decapod. Generated projections do not become independent
sources of truth.

Agents edit semantic spec prose directly in the workspace. The CLI owns generated
blocks, manifests and other control-plane state. A fingerprint refresh alone
fails the material-spec requirement with `FINGERPRINT_ONLY_SPECS`. Refresh that
would discard authored content stops with `SPEC_REFRESH_AUTHORED_CONTENT_LOSS`;
preserve the document and resolve the boundary problem rather than delete its
obligations.

Fresh task workspaces seed a current governance template. Repeated calls, branch
renames and rebases preserve the active journal; accepted history remains in Git.
An explicit new-PR boundary is a deliberate reset. Handoffs retain uncertainty,
unresolved assumptions, proof references and the exact candidate under review.

## Local runtime and workspace operations

Local storage uses the published Dactyl dependency and a host SQLite shared
library. Startup honors `DACTYL_SQLITE_LIBRARY`, then machine-local runtime
configuration, then host discovery. A discovered path is saved outside the
repository. Missing support produces `LOCAL_SQLITE_RUNTIME_REQUIRED` with the
supported installation or library-path remedy. Cloud-backed startup does not
probe or require local SQLite.

## Service Level Objectives

The implemented operational limits apply to bounded invocations. This daemonless
product does not define a measured service-availability or request-latency SLO.
Hosted dependencies need their own project-specific objectives and evidence.

Workspace/control subprocesses have a 15-second deadline; image builds have a
600-second deadline. Output is drained without pipe backpressure and capped at
64 MiB per stream. Failure terminates and reaps owned children. A timeout is a
recovery error, never evidence that a branch, task or container is absent.

## Workspace preparation and cleanup

Task claim acknowledgment precedes optional container preparation, which runs on
the requesting client without a broker election or datastore lock. Preparation
failure remains a warning on the successful claim. A durable receipt prevents a
retry from repeating an already-started launch; inspect recovery before retrying.
`DECAPOD_CLAIM_AUTORUN=0` disables this optional preparation.

On macOS/Windows, an unreachable detected Podman service may use the bounded,
noninteractive `podman machine start --quiet --no-info --update-connection=false`
path, followed by another service probe. This does not launch Podman Desktop or
change the default connection.

On Linux hosts running rootless Podman with the `cgroupfs` manager on cgroup v2
without a user systemd instance (`#1820`), `decapod auto container run` (and
claim-triggered container preparation via `src/decapod/plugins/container.rs`)
retains full `--cpus`, `--memory`, and `--pids-limit` enforcement and never
disables cgroups. Operators or agents may specify a validated delegated parent
through `--cgroup-parent` or `DECAPOD_CONTAINER_CGROUP_PARENT`, or run inside a
delegated cgroup v2 subtree whose writable non-root ancestor enables `cpu`,
`memory`, and `pids` in `cgroup.subtree_control` for automatic selection.
Invalid values fail closed with `container_invalid_cgroup_parent` before runtime
invocation, and OCI/cgroupfs creation or limit-enforcement permission errors emit
`container_cgroup_permission_denied` rather than `container_workspace_permission_denied`.

The explicit container-workspace launch hint makes a verified online backup in a
private temporary directory, mounts it read-only and seeds container-local tmpfs.
Backup failure prevents launch. Container-copy writes are ephemeral and are not
merged into host state. Existing automatic container-run datastore sharing is a
separate supported route.

Cleanup preserves unknown or unverified resources. A force-prune request still
requires exact ownership, directory identity and lifecycle evidence. Active
claims protect local clones as well as registered worktrees. Container recovery
uses the recorded Docker/Podman backend and immutable container identities; an
unavailable runtime preserves the resource for later recovery. Process mocks do
not establish real container-interruption behavior.

Checkout retirement preserves populated or unreadable checkout-local governance
stores, any database sidecars, and nested managed workspaces. The collector
checks again immediately before removal. An empty state directory, a zero-byte
placeholder, and a verified pristine SQLite shell remain eligible when the
checkout passes the existing ownership, integration and quiescence checks.
Cloud retirement preserves any checkout-local database file without opening it.

## Validation and publication

When source and required governance material are ready, the agent enters the
validation phase through plain `decapod validate`. The configured flow owns build
prerequisites, verification and tests. The agent does not run a separate build
as an entry requirement. It follows reported configuration, source or evidence
repairs, checkpoints the repaired candidate when required, and re-enters
validation. Human intent, decisions and access constraints still govern the work.

`decapod validate` evaluates the exact work branch, accepted target, governance,
reviewed workflow definitions, toolchain and complete applicable check profile.
Missing, empty, stale, running, skipped-required or failed evidence returns
nonzero. Material, history, policy, workflow, toolchain or target changes invalidate
an earlier readiness result.

Branches may be pushed during iteration. PR creation, including drafts, remains
held until intent is converged, the branch is mergeable and full validation
succeeds. `govern project-check` proves bounded prerequisites only. In GitHub
Actions or Buildkite, validation runs bounded local gates with `scope=ci_local`
and `publication_ready=false`; it never submits or waits for another preflight.
A CI flag cannot authorize publication.

Native execution is the default validation route. Enabling
`proof.validation_buildkite_preflights` moves the required checks to Buildkite on
the same claimed workspace branch. Validation uses non-forced push or exact-tip
reuse, collects authenticated execution evidence and rechecks candidate, target
and attempts. It creates no temporary branch, does not run a duplicate local
prerequisite suite, and never deletes the work branch. Independent GitHub Actions
results neither satisfy nor block this Buildkite profile.

Host handoff may transport the same exact candidate to the same branch. A pending
handoff returns nonzero; adoption independently checks unchanged source, tree,
target and remote tip. Different commit identity requires checkpointing and a new
handoff. Edited success records cannot substitute for provider custody.

The source-PR profile proves actual required compile, test and build execution.
Release-only packaging is outside that profile; simulated publish/deploy steps
never prove delivery. Validation itself does not open a PR, create a release/tag,
upload packages or images, or deploy.

### Exact-Candidate Proof Binding and Continuous Invalidation

Full validation binds its recorded proof in `src/decapod/core/validation_history.rs`
(`CompletionRecord`, `ValidationBinding`, and `HistoricalTaskBinding`) and
`src/decapod/core/readiness_evidence/material.rs` (`MaterialIdentity`) to the exact
candidate commit SHA (`head_revision`), canonical tracked `tree_digest`,
`accepted_base_revision`, repository/workflow/configuration/toolchain digests, active
`workunit` subject, task ID, and claim `lease_generation`:

- **Source, commit, and history changes:** Uncommitted working-tree edits, new
  commits, tree-preserving `git commit --amend`, and `git rebase` immediately
  invalidate earlier candidate readiness; rebased commits lacking a checkpoint
  bound to their rewritten tree fail `decapod validate` with
  `GOVERNANCE_CHECKPOINT_MISSING` until re-checkpointed and re-validated.
- **Target and custody changes:** Advancing the accepted target branch blocks
  stale completion and publication, and renewing a task lease (`decapod todo renew`,
  incrementing `lease_generation`) immediately invalidates prior completion history
  and workunit checkpoints (`VALIDATION_HISTORY_TASK_STALE` on `todo done --validated
  --commit`, `govern workunit transition --to verified`, and `govern workunit resume`).
  To surface avoidable mid-validation lease expiration before long provider runs,
  `validation_history::capture_task_binding_with_budget` calls the read-only
  `todo::ensure_validation_lease_ttl` guard *before* freezing `HistoricalTaskBinding`.
  Validation renews only with explicit opt-in. The mode is
  selected by `DECAPOD_VALIDATE_LEASE_TTL`: `warn` (default) emits a
  `VALIDATION_LEASE_TTL_LOW` stderr advisory with the exact `decapod todo renew --heartbeat`
  command and continues with custody untouched; `strict` fails fast with
  `VALIDATION_LEASE_TTL_INSUFFICIENT`; `renew` is an explicit operator opt-in that
  extends the claiming agent's active deadline against the observed generation.
  The same-holder heartbeat is journaled and preserves the task revision, lease
  generation and workunit custody binding. An explicit `todo renew` without
  `--heartbeat` remains a fenced custody rotation.
- **Open file descriptor limits (`RLIMIT_NOFILE`):** On Unix hosts with restrictive
  default soft limits (such as macOS `ulimit -n 256`), `bounded_process::configure_child_nofile_limit`
  and `raise_nofile_soft_limit_in_child` raise the soft `RLIMIT_NOFILE` of spawned
  `validate` / `govern project-check` workers and child test/tooling harnesses toward
  `min(hard_limit, 65536)` with graceful fallbacks (`10240`, `4096`) without failing
  spawn. `system doctor check` warns when the shell soft limit is below `4096`, and
  `validate_open_file_limits` emits a non-blocking `RLIMIT_NOFILE_LOW` advisory when
  hard caps keep the worker below `4096`.
- **Bounded `project-check` timeout observability and refresh preservation (#2116):**
  The supervised `__project-check-worker` updates its ephemeral private progress
  file via atomic temp-file rename without per-gate temp-directory `fsync`
  (`write_ephemeral_progress_file`), keeping no-op gates near `0ms` while
  capturing the active gate (`validate_repo_store_dogfood`,
  `validate_project_specs_docs`, etc.) and any completed in-worker
  `--refresh-specs` actions. When `decapod govern project-check --format json`
  or local `decapod validate --format json` hits `VALIDATE_TIMEOUT_OR_LOCK`,
  stdout preserves the completed `self_heal` refresh actions and exact active
  gate with `publication_ready=false` and `report=null` while exiting nonzero
  with the typed stderr diagnostic so automation never observes empty JSON or
  loses track of refreshed pins/manifests.
- **Partial and local scopes:** `GITHUB_ACTIONS=true` / `BUILDKITE=true` runs
  (`scope=ci_local`, `publication_ready=false`, `readiness=null`), `govern
  project-check` (`publication_ready=false`), and `validate --snapshot-prepare`
  never record full completion history or satisfy `workspace publish` / `todo done`.
  `canonical_local_target = true` proves `scope=repository_local_git_readiness`
  with `publication_ready=false` and blocks `workspace publish` with
  `LOCAL_TARGET_PUBLICATION_UNSUPPORTED`.
- **Immutable historical lookup:** `decapod qa verify commit <sha>`
  (`src/decapod/plugins/verify.rs::VerifyCommand::Commit`,
  `validation_history::lookup`) inspects only the immutable observation recorded for
  that exact `<sha>` (`scope=historical_validation`, `publication_ready=false`) and
  never transfers readiness to amended, rebased, newer, or lease-rotated
  candidates. Actual-binary end-to-end coverage lives in
  `tests/exact_candidate_governance_1052.rs`.

## Monitoring

Agents inspect supported command status, task/workspace state, trajectories,
validation reports and maintenance diagnostics at work boundaries. Retain the
exact result, candidate identity, failing gate and proof reference so a later
invocation can distinguish a current blocker from historical evidence. A missing
check, unavailable provider or timed-out operation remains visible; it is never
recorded as a passing health signal.

## Release and Migration Readiness

After an upgrade, the next normal governed command performs protected,
idempotent migration and legacy-event reconciliation before consuming runtime
evidence. Existing-project initialization uses the same path. Successful
migration receipts retire legacy JSONL inputs; they are not rescanned as a live
authority. Human-authored overrides are validated, never mechanically rewritten.
Conflicts preserve source artifacts and stop with an actionable error.

When a migration notice appears, inspect the managed ledger and catalog through
`decapod system migrations --format json` (and `decapod system doctor check`)
instead of directly opening `.decapod/managed/*` files or inferring cwd-relative
paths from a governed worktree. `MigrationReport::agent_instruction` and
`inspect_migration_state_at` (`src/decapod/core/migration.rs`) report the actual
resolved `decapod_root` alongside pending migrations, applied entries, catalog
entries, legacy database/recovery checks, and concrete remediation instructions
without consuming the pending transition counter or initializing storage. Confirm
completion and verification from that inspection output; the notice alone is not
proof. Failed migration follows supported backup/restore diagnostics; unresolved
corruption or unsupported recovery requires human judgment.

Release artifact jobs use `assets/tools/release_cpu.rs` through the scoped
`.github/scripts/release-build.sh` wrapper. Rust estimates available parallelism
from runner affinity and accessible CPU quotas; a lower positive runner
`CARGO_BUILD_JOBS` budget is preserved and discovery failure selects one job.
Hidden resource limits and memory pressure are not inferred. The ordinary Cargo
job cap and the four declared artifact targets remain separate from this
release-job override. Only observed artifact builds can establish a throughput
improvement; source validation alone makes no four-platform packaging claim.

### Current Release Alignment (v0.160.0)

The `v0.160.0` release aligns the workspace package version in `Cargo.toml`,
root package entry in `Cargo.lock`, and managed projections refreshed by the
`0.160.0` binary. `.decapod/managed/Dockerfile.decapod` pins the `v0.160.0`
image and `DECAPOD_VERSION=0.160.0`, and the managed spec manifest records
`decapod_release = "0.160.0"` alongside current codebase attestations.
Repository entrypoints (`AGENTS.md`, `CLAUDE.md`, `CODEX.md`, `GEMINI.md`)
remain tool-managed and refreshed via `decapod validate` or `decapod rpc --op specs.refresh`.

## Incident Response

Preserve the failing operation's diagnostics and affected state. Stop dependent
mutations when ownership, integrity or authority is unresolved. Use the supported
recovery path, then verify its result before resuming; escalate unsupported
repair or a required human decision with the exact blocker.

The maintenance interface distinguishes three operations:

- `decapod data db verify`: read-only typed integrity diagnostics
- `decapod data db backup --destination <unused-path>`: verified SQLite online
  backup, including WAL/SHM consistency, published atomically as a standalone file
- `decapod data db recover --preserve-original-at <unused-sibling-path>`: explicit
  logical rebuild with the original and sidecars preserved, followed by verified
  activation; never implicit startup repair

Recovery requires writer quiescence and no same-process Dactyl connection to the
target. Successful recovery preserves application data, schema, `user_version`
and `application_id`, and activates DELETE journal mode. Contention, unavailable
runtime/storage, malformed or corrupt databases, unsupported capabilities and
recovery/rollback failures remain distinct diagnostics with Dactyl's
`failure_code`. A blocked rollback may leave the original at its archive path.
Inspect preserved paths before resuming.

`STORAGE_UNSAFE_PERMISSIONS` stops without changing modes. Review ownership,
sharing and links rather than recursively chmodding state or deleting locks.
External SQLite writers and filesystems with unreliable locking or rename
semantics remain outside the coordination guarantee. Details are in
`docs/storage-permissions.md`.

## Optional services

Required inference is bounded and one-shot, with fresh recurrent state and no
background process. Unsupported hardware, missing/changed artifacts, timeout,
overflow or ambiguous output abstains. Current calibration is general upstream
decision calibration, not an established code-readiness risk guarantee. Historical
Jev evidence is readable but never appended, reset or used for new readiness.

Cloud storage is explicitly configured and uses separate cloud authentication.
Availability of a client library or registry package does not prove a hosted
service works. External access denials require resolution within existing
authority, never automatic credential changes or permission expansion.

## Maintaining Decapod's distribution

The reviewed `.github/workflows/*.yml` files define this repository's CI and
release behavior. Buildkite can import those definitions; it does not require a
second repository pipeline. Adapter runner, matrix, artifact, secret, environment
and deployment capabilities need independent proof. A green GitHub run does not
prove Buildkite publication permissions, and a successful importer does not prove
release or Pages delivery.

Source CI requests read-only repository access. Disposable governance fixtures
use private exact-tree checkouts and process-local permission isolation. Parallel
integration runners consume their own commit's relocated test artifact; shard
identifiers select known groups. Empty or malformed inventories fail rather than
silently reduce coverage. Release/deployment retries require their own authority.

A verified version-only range may reuse source lint/test coverage from the prior
code merge. Candidate build, Decapod validation and release-packaging checks remain
active. The complete immutable range must contain only package-version, matching
root lock-version and changelog metadata; mixed source/release ranges and
unprovable history take the ordinary source-check path. Release-only material-spec
and projection handling use exact proofs, never branch names or labels.

Code PRs carry release-bound entrypoints, the managed Dockerfile pin, specifications
and governance. Release automation compiles and publishes approved artifacts;
on a release merge native GitHub Actions publishes `packages.default` to the
`decapod` Cachix cache only after a credential-free release-owner gate and
proof job succeed. A separate native publisher rebuilds, smoke-checks and
proves Linux reproducibility before uploading. Missing or invalid
`CACHIX_AUTH_TOKEN` fails publication closed; Buildkite imports and manual runs
never resolve the publisher's secret;
it does not directly mutate master or open a projection-healing PR. A later agent
iteration refreshes projections for the installed release in its claimed workspace.
Documentation drift workflows report changes without committing to PR branches.

GitHub release tags start separate archive and image workflow runs. Native
archive jobs, manifest hosting and announcement remain in `release.yml`.
`release-images.yml` starts the existing glibc and musl publishers on the
same tag. Both workflows check release ownership before accessing publisher
credentials. Operators can retry an eligible archive job after the archive
workflow finishes while images continue in their own run. Verify each
artifact against the tag, signed source, run attempt, and public digest.

The generated universal agent contract must fit its 120-line validation budget.
When an embedded template changes, the agent can use the exact candidate binary
built during validation to regenerate projections through Decapod, checkpoint
the coherent result, and validate again. An intermediate work-branch build is
not publication readiness; the final source, projections, and proof must agree.

`Cargo.toml` owns the package version. `dist.toml` selects only the `decapod` product
binary for release archives; feature-gated contributor tools are not release
products. The locked registry dependency must support package and publish dry-run
checks. Nix uses the locked Rust toolchain and dependency source; CI does not update
`flake.lock`. Native Nix checks cover `x86_64-linux` and `aarch64-darwin`; exposed
`x86_64-darwin` and `aarch64-linux` outputs are not continuous CI proof.

The Nix package output carries the SQLite runtime library the local store adapter
loads dynamically (#1536): `packages.default` is wrapped so `LD_LIBRARY_PATH`
points at the flake's `sqlite` lib dir, keeping that store path in the runtime
closure, and `packages.sqlite-runtime` exposes the library explicitly for callers
that need a known store path. A plain `nix run github:DecapodLabs/decapod` therefore
works on hosts without a global `libsqlite3` (e.g. Guix System) without a
host-specific `LD_LIBRARY_PATH`; when no library is found, the
`LOCAL_SQLITE_RUNTIME_REQUIRED` error names this flake output as the supported
setup alongside the OS package and the `SQLITE_LIBRARY_ENV` override.

## Source validation and documentation delivery

Constitution schema validation in `.github/workflows/constitution-sync.yml` runs
on ordinary branch pushes and pull requests. A release tag names an already
validated source commit; it does not provide a branch comparison range. The
workflow excludes tag pushes while retaining the immutable source-context
verifier and both ordinary and accepted-tip schema checks.

Documentation builds remain measured source checks on GitHub Actions and
Buildkite. In `.github/workflows/docs.yml`, the build job records a positive
native hosted-runner identity before uploading a Pages artifact. The deployment
job requires that output and the master branch before it can be scheduled.
GitHub-compatible environment variables or missing Buildkite markers alone do
not establish native ownership. Imported builds retain a generic site artifact
and validation custody, without starting the GitHub Pages deployment job.

The Docs runner installs mdBook v0.4.40 from the pinned Linux archive. The fetch makes at most three attempts and verifies SHA-256 before extracting the binary. A terminal download or digest error stops the Docs run before adding any executable to the runner path. Review changes to the installer in the required proof source inventory before publishing the workflow.

## Recover work from immutable checkpoint gaps

First use `govern artifacts verify-checkpoints --base-branch <accepted-sha>
--head-ref <source-sha> --target-base <branch> --format json`. Preserve the source
branch/task and returned failures. A later checkpoint cannot prove a checkpoint
existed in an earlier immutable commit. Unavailable input is not a proven gap.

Create and claim a new task, use normal `workspace ensure` from the accepted
target, and enter its returned verified checkout. Before advancing that branch,
run `govern artifacts record-history-recovery --source-ref <source-sha> --reason
<reviewed-rationale>`. Review/reauthor selected source without importing old
governance or invalid ancestry. Run `govern plan review-spec` for current
interfaces/architecture/security, refresh projections, then stage, checkpoint
and commit the present observation. Resolve its returned `history-recovery:<sha>`
obligation with the archived observation and relevant current evidence references;
checkpoint/commit that resolution and run complete independent validation.
This recovers current work. It leaves old history unproven and enables no waiver.

## PR1663 integrated storage behavior

Do not install or run the compaction candidate against the machine coordination store while repairing this PR. Existing forward migration, backup/parity and format guards are part of the proposed behavior and must be exercised on disposable hosted fixtures. VACUUM remains explicit-only; historical benchmark percentages are not a new production measurement.

## Projection performance budgets and bounded retention operations (#1734)

- **Reproducible baseline measurement:** Run `cargo test --test projection_performance_budgets_1734 -- --ignored --nocapture` (optionally setting `DECAPOD_PROJECTION_BENCH_REPORT=<path>`) against disposable temporary stores to reproduce the measured baselines for indexed vs. unindexed subject cursor queries, unbounded vs. bounded event pages, concurrent WAL writer/reader contention, and multi-worktree enumeration. Always-on CI coverage runs via `cargo test --test projection_performance_budgets_1734` and `cargo test --lib core::projection_budget`.
- **Degraded-mode triage:** When a read-only observer receives `status = "degraded"` on `EventProjectionPage` or `WorktreeProjectionPage`, inspect `degraded_reasons` rather than treating the response as complete:
  - `response_byte_budget_exceeded` / `scan_budget_exceeded` / `worktree_budget_exceeded` / `wall_time_budget_exceeded`: resume incrementally from `cursor.next_seq` or `next_cursor`, or raise the caller budget within `HARD_MAX_*` limits. When the very first single event exceeds `max_response_bytes`, `next_seq` stays pinned before that record so no event is silently skipped.
  - `reader_contention_deferred`: an exclusive maintenance lock or heavy write burst held the datastore beyond `reader_lock_timeout_ms`; retry with backoff without interfering with writers.
  - `cursor_behind_retention_floor`: explicit bounded retention pruned events through `cursor.retention_floor_seq`; verify `cursor.retention_anchor_sha256` against the prior window and resume from the retained floor.
- **Explicit bounded event retention:** `core/projection_budget.rs::apply_bounded_event_retention` is explicit-only and never runs implicitly on read paths. It computes a chained SHA-256 `EventRetentionAnchor` in `meta(namespace='event_retention')` inside `BEGIN IMMEDIATE` before deleting cold rows, preserves original surviving `seq` numbers, and ensures future `events::append_on_conn` calls remain strictly monotonic even after a full `keep_latest = 0` prune.

## Headless agent operations and forge-independent delivery runbook (#2216)

- **Non-interactive session lifecycle**:
  - Provision a bounded local session without TTY or stdout secret printing via `decapod session acquire --password-file <private-0600-path> --format json` (or supply a secret via `--password-stdin`), then export `DECAPOD_AGENT_ID`, `DECAPOD_SESSION_PASSWORD`, and `DECAPOD_SESSION_NO_AUTO_ACQUIRE=1` for every worker invocation across both the repository root and managed `.decapod/workspaces/*` worktrees.
  - Extend active TTLs with `decapod session renew --format json` or rotate secrets atomically with `decapod session renew --rotate --password-file <next-path> --format json`; expired (`SESSION_EXPIRED`) or revoked (`SESSION_REVOKED`) sessions require explicit re-acquisition rather than silent auto-login.
- **Three-tier delivery qualification**:
  - **Tier 1 (`local_verified`)**: `canonical_local_target = true` under accepted `repo.pr-readiness.v1` validates repository-local readiness (`scope = repository_local_git_readiness`, `publication_ready = false`, `git_published = false`, `forge_admitted = false`) and refuses `workspace publish` (`LOCAL_TARGET_PUBLICATION_UNSUPPORTED`).
  - **Tier 2 (`git_published`)**: non-GitHub Git remotes or explicitly accepted bare local Git remotes (`repo.allow_local_git_delivery_remote = true` under accepted `repo.pr-readiness.v1`) run exact-candidate `decapod validate` and pure-Git `decapod workspace publish` + independent `git ls-remote` readback without requiring `gh` on `PATH`, emitting `delivery_tier = "git_published"`, `remote_verified = true`, `git_published = true`, `forge_admitted = false`, `pr_verified = false`, and `forge PR admission N/A (non-GitHub remote)`.
  - **Tier 3 (`forge_admitted`)**: GitHub remotes retain existing `gh` PR admission verification (`delivery_tier = "forge_admitted"`, `forge_admitted = true`, `pr_verified = true`) and reviewed CI preflights (`decapod.pr-readiness.v1`).

## Maintainer Signer Provisioning, Disk Preflight Triage, and CI Rerun Operations (#2866, #2867, #2869, #2870, #2882)

- **Zero-CLI pre-PR GitHub Issue contract-transition approval (`#2882`)**: When an agent hits `ACCEPTED_BASE_VERIFIER_FAILED` for an intentional breaking change before opening a PR, the agent runs `decapod govern policy contract-transition prepare --path <PATH>... --reason "<REASON>"` and presents the diff and `transition_id` to a repo owner/maintainer; the maintainer approves from GitHub in the browser by commenting `approve <transition_id>` on the tracked issue (zero terminal commands or keyfiles), and the agent consumes it via `decapod govern policy contract-transition consume --github-issue <ISSUE_NUMBER> --path <PATH>... --reason "<REASON>"` before running `decapod validate`.
- **Maintainer Ed25519 signer enrollment (`#2867`)**: Legacy offline signing remains available when needed: from a human terminal with `DECAPOD_AGENT_ID` unset, run `decapod govern policy maintainer-signer init --key-id <owner-id>` to generate an external `0600` key under `~/.config/decapod/keys/` and register its public key in `~/.config/decapod/maintainer-signers.json` without clobbering existing `webauthn_keys` passkey entries (`contract-transition sign` also accepts standard 48-byte PKCS#8 v1 Ed25519 DER keys matching enrolled signers). Inspect configured signers anytime via `decapod govern policy maintainer-signer status`.
- **Startup disk-headroom failure triage (`#2869`)**: When `decapod validate` fails fast with `WORKSPACE_DISK_SPACE_LOW` before executing test suites, inspect eligible merged worktrees reported in the error detail and run `decapod workspace prune-merged` (or free volume space above the 32 GiB reserve + `[workspace].validate_headroom_bytes`) before retrying.
- **Failed-jobs-only CI recovery and advisory warnings (`#2870`)**: When an unacquired hosted-runner capacity cancellation triggers automatic retry, Decapod requests `POST .../rerun-failed-jobs` so passing prior-attempt jobs preserve verified custody without redundant execution. Accepted-base `[proof].advisory_ci_jobs` flakes emit `stage=advisory_job_warning` diagnostics without stalling required publication proof.
- **Sidecar migration witness inspection (`#2866`)**: Active cutover checkpoints and receipts reside in `<parent>/<repo>.decapod/.local/witnesses.db` (`host_kv_meta`, namespace `state_migration`) under exclusive lock `$TMPDIR/decapod-locks/state-migrate-<repo-hash>.lock` (not `.decapod/data/migration_checkpoint.json`).
- **Headless CI/container sidecar operation (`#2874`)**: Non-interactive containers (including `nektos/act` and headless Linux CI runners) no longer require external `GIT_TERMINAL_PROMPT=0` environment workarounds to avoid `/dev/tty` hangs on unauthenticated sidecar remotes; `sidecar_state.rs` enforces non-interactive Git subprocesses unconditionally.

## Native cloud history (#2872)

An existing manifest chain continues in its original format. Use an explicit migration with independent ancestry verification before moving such a chain to Git. A failed compare-and-swap may leave unreachable staged objects. Recheck the authoritative ref before interpreting a staged identifier as a published revision.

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

- Repository signal fingerprint: `bc97c9212ee81dfae5fc0bde8bf9a8647cef82d1b1bb2384c9a96115936f71c3`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (14 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (44 files), `bindings/` (9 files), `docs/` (4 files), `examples/` (1 files), `packages/` (4 files), `src/` (389 files), `tests/` (409 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->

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
