# Semantics

## Completion Replay Idempotency & Migrated No-Proof Prerequisite Semantics (#2479, #2781, #2811)

- **Whole-binding completion replay idempotency**: Replaying `repair_completed_task_proof` with an unchanged verified binding after revision verification returns the existing `TaskCompletionReceipt` unchanged without advancing `proof_revision`; attaching verified commit-bound proof to a migrated no-proof receipt clears `migrated_no_proof` and increments `proof_revision` monotonically.
- **No bare-frontier prerequisite trust**: Membership in `ActiveFrontierState.completed_ids` never by itself satisfies a prerequisite during task completion; both completion paths require cold-archive verification of `ArchivedTaskDisposition::CompletedWithProof`, failing closed on `ArchivedUnfinished`, `CompletedClaimedOnly`, and `MigratedTerminalNoProof`.
- **Advisory token estimation vs. authority (`#2572`, `#2766`)**: Deterministic `decapod-lex-v1` token counts in `budget_advisory` bound optional advisory excerpts offline without altering authoritative directives or claiming delivery/consumption proof.

## Completion, Unfinished Archival, Unknown Prerequisites & Proof Applicability (#2479, #2781)

- **Unfinished archival vs. claimed completion vs. verified commit-bound completion**: Archiving an unfinished task terminates active work (`WorkClaimStatus::Abandoned`, `ActiveFrontierState.archived_ids`, `verification_status = "ARCHIVED"`) and NEVER satisfies dependent prerequisites or verified readiness. Claiming completion (`todo done` without commit-bound proof, `verification_status = "CLAIMED"`) marks a task closed without establishing independent proof and keeps dependent readiness blocked until repaired with verified commit-bound proof (`repair_completed_task_proof`). Only a verified commit-bound completion (`verification_status = "VERIFIED"`, valid canonical `CompletionRecord` matching candidate commit SHA, record digest, repository identity, and active requirement applicability) satisfies dependent readiness.
- **Unobserved vs. ready vs. blocked prerequisite graphs**: An unobserved prerequisite graph (`DependencyReadinessState::Unobserved`, such as task-only cloud reads or absent SQLite subject rows) is distinct from an observed empty prerequisite set (`DependencyReadinessState::Ready`) and is never ready. Conflicting prerequisite observations for the same task ID remain blocking regardless of input order.
- **Loss of proof applicability**: Validated proof is historical evidence bound to exact commit, repository identity, and requirement version. Revoking or superseding a validation record, or making a new requirement version `Effective` for a `req:in_force:<rule>` task (even if later wording matches an earlier version), immediately causes current readiness to reflect loss of applicability without deleting historical records; `Draft` requirement versions never alter current applicability, and `req:pinned:<rule>@<version>` tasks stay bound to their pinned version until revoked or superseded.

## Human review and forge approvals (#2783)

`requires_review` on a resolved delivery contract records the accepted repository's explicit human review requirement. Forge review satisfaction is an independent observation. An agent may complete a validated PR when the repository permits it and the forge confirms every applicable rule, including an empty set of required reviews. An unknown policy or review result carries no permission.

## Regression fixture proposal, replay honesty, and advisory grader semantics (#2696)

- **Proposal vs admitted fixture vs verified proof**: A `RegressionScenarioFixtureProposal` (`decapod.eval-regression-fixture-proposal.v1`) is an unaccepted proposal (`proposal_only = true`, `auto_applied = false`, `grants_readiness = false`). Admission into an `EvalPlan` occurs only through existing repository governance and explicit required-case registration; verified regression proof (`decapod.eval-regression-proof.v1`) requires actual failing baseline plus passing candidate execution against independent deterministic checks bound to exact `(repo, revision, subject_digest)` and exact `(input, test, policy, compiler)` hashes. A baseline that passes a `require_failing_baseline` regression case is classified `baseline_did_not_fail` (`EVAL_REGRESSION_BASELINE_DID_NOT_FAIL`), never `pass`.
- **Execution mode & external state honesty**: `deterministic_offline_replay` is valid ONLY with `mocked_deterministic` external state. `nondeterministic_live_rerun`, `repeated_run`, and `unknown_external_state` runs preserve explicit mode counts and set `claims_offline_determinism = false`; live or unknown external state cannot silently claim offline determinism (`EVAL_DETERMINISM_CLAIM_INVALID` / `EVAL_EXECUTION_MODE_MISMATCH`).
- **Case partitions & advisory model graders**: `regression`, `adversarial`, and frozen `holdout` partitions are evaluated per case so any required-case or holdout failure dominates an unchanged aggregate mean/CI. Versioned advisory model judgments (`pass | fail | unknown`) are observations bound to exact `observation_digest` that record deterministic disagreement and model/prompt sensitivity while remaining strictly non-authoritative (`grants_independent_proof = false`, `authorizes_promotion = false`).
- **Failure-family investigation index vs common root cause & occurrence identity (`decapod.eval-failure-family-index.v1`, `#2696`, `#2476`, `#2589`)**: Grouping comparable redacted failure observations by `(verified_predicate, applicable_subject, signature_version, normalized_failure_signature)` defines a deterministic investigation index (`signature_role = "investigation_index_only"`, `common_root_cause_asserted = false`), never an assertion that grouped occurrences share a common root cause. Identical redeliveries collapse only when a non-conflicting stable `delivery_identity` and identical `event_payload_digest` hold; conflicting payloads for one `delivery_identity` stay distinct as `ConflictUnresolved` (`FailureIdentityConflict`), missing-identity events never deduplicate (`distinct_attempt_count_exact = false`), classification corrections preserve original provenance in `classification_history`, later successful unrelated calls (`RelatedCallObservation`) never close earlier obligations, and any post-repair failure reopens the family as `ReopenedByRecurrence`.

## Individual and aggregate evidence (#2636–#2638)

An approved contribution identifies a specific reviewed revision with live
custody. A compatible batch preserves each such revision in dependency order.
A passing batch establishes evidence only for that exact composition on that
base. It does not transfer a verdict to a subset, a different order or a
replacement head. Closure requires evidence of acceptance.

## How agents use the project record

The public mental model distinguishes the requested outcome, the agent’s interpretation, the authority for an action, and the evidence for a particular revision. A recorded business rule can explain why code changed. An earlier exception remains limited to its original scope. A later agent checks the current requirement and verifies the new candidate before claiming that the change satisfies it. Darkmatter exposes recorded work for inspection. Observing a decision grants no authority to repeat it.

## Lease custody authority vs checkpoint identity and crash recovery (#1892, #1935, #1934, #1763)

- **Custody continuity across active heartbeat extension (`#1892`)**: Extending an active lease via `todo.heartbeat` (`todo renew --heartbeat` or `DECAPOD_VALIDATE_LEASE_TTL=renew`) preserves exclusive custody (`assignee`, `lease_generation`, `revision`, `contract_digest`) while updating `lease_expires_at` and journaling a new `checkpoint_digest`. Validation archival (`finish_archive`), current workunit proof lookup (`lookup_current_workunit`, `current_workunit_proof`), and publication readiness (`PublicationReadiness::verify_current`) treat unchanged custody with a same-generation active heartbeat as continuous custody (`same_custody_authority` / `matches_custody_authority`), whereas `todo renew` without `--heartbeat`, expiry, release, takeover, or contract mutation rotates/revokes custody and invalidates prior proof (`VALIDATION_HISTORY_TASK_STALE` / `PUBLICATION_CUSTODY_CHANGED`).
- **Crash recovery & advisory lock non-deletion (`#1934`, `#1935`, `#1763`)**: Uncommitted SQLite WAL transactions roll back on process death (`SIGKILL`), advisory `.lock` sidecars remain on disk without unlinking while OS `flock` state returns to `Unlocked`, journal/SQLite drift or torn/missing `workunits/*.json` projections require explicit bounded recovery (`todo journal checkpoint` / `recover_workunit`), unrecognized divergent JSON projections return `WORKUNIT_PROJECTION_CONFLICT` without overwriting, and publication refuses any post-validation source, accepted-base, policy, or custody drift (`PUBLICATION_PROOF_SUBJECT_CHANGED`, `PUBLICATION_LAYA_CHANGED`, `PUBLICATION_MATERIAL_BASE_CHANGED`, `PUBLICATION_CUSTODY_CHANGED`).

## Datastore encoding evolution, floor refusal, and rollback semantics (#1937)

- **Canonical digest invariance across lossless encodings**: Reconstructed `TaskProjection` digests (`projection_digest`) remain identical across `v1` inline and `v2` externalized (`codec_version` `0`/`1`) checkpoints, and `events_logical_sha256` remains identical across verbose legacy envelopes and `_ce_v1` compact envelopes while preserving original proof bytes (`proof_plan`, `verification_artifacts`, `last_verified_notes`).
- **Non-mutating fail-closed compatibility guards**: Below-floor binaries (`< 0.144.2`), future `format_version > 2`, future `min_reader_version`, or malformed `storage.*` metadata refuse reads and writes (`STORAGE_FORMAT_INCOMPATIBLE`) without mutating `decapod.db`; future `min_writer_version` admits read-only queries while refusing all write/migration entrypoints.
- **Additive vs strict proof-bound deserialization**: Event payloads (`events.payload`, including `_ce_v1` and `federation`), `verification_artifacts` JSON, and migration JSON ledgers preserve additive optional fields losslessly, whereas proof-bound `Checkpoint` and `task_transfer::Bundle` structs enforce `#[serde(deny_unknown_fields)]` and fail closed on missing mandatory or unknown structural fields.
- **Atomic upgrade rollback**: Failed or aborted upgrades under `migration::check_and_migrate_with_backup_report` roll back both `.decapod/data/` and `.decapod/managed/migrations/{applied,catalog}.json` + `.decapod/managed/version_counter.json` so retries recover cleanly.

## Cloud parity boundaries and 4-layer constitution precedence (#1895, #877)

- **Logical parity vs unsupported Cloud operations (`#1895`)**: `decapod.cloud-parity-matrix.v1` strictly separates supported Cloud equivalents (task lifecycle, ordered events, single-winner CAS claims, repository-bound `operation_id` idempotency, stale `task_revision` rejection, commit/policy-bound submit captures) from unsupported operations (`todo.lease.renew`, `todo.claim.shared`, `todo.edit`, `todo.comment`, `todo.handoff`, `todo.archive`, `todo.transfer.export_import`, `todo.journal.reconcile_legacy`, `qa.verify.commit`, `data.database.maintenance`), preventing blanket parity claims or silent local SQLite fallback.
- **Deterministic 4-layer constitution authority (`#877`)**: Constitution resolution follows `binary_embedded` (layer 1) -> `organization_overlay` (layer 2) -> `repository_project_override` (layer 3) -> `task_context_projection` (layer 4). Directive overridability (`DirectiveOverridability::Overridable`, `ExtendOnly`, `NonOverridable`) and visibility (`DirectiveVisibility::Shared`, `OrganizationPrivate`) govern whether `.decapod/OVERRIDE.md` can amend controls and whether rule bodies appear in portable context bundles, while `AuthorityChainProvenance` preserves layer digests and order (`TaskContextProjection` remains non-authoritative).

## Capability contract status & composite consequence semantics (#1906)

- **Status orthogonality (`ContractStatus`)**:
  Distinguishes `declared`, `observed`, `currently_verified`, `incompatible`, `unsupported`, and `stale`. Syntactic interface compatibility (`syntactically_compatible`), observed single-transaction behavior (`observed_behavior_verified`), and user-intent correctness (`user_intent_correctness_established = false`) are never conflated; an HTTP 200-shaped client response never overrides missing service fields, dropped error classes, renamed operations, auth scope drift, or revision mismatch.
- **No self-certification**:
  A contract descriptor setting `declared_status = "currently_verified"` or `is_self_reported = true` is rejected with `SelfVerificationRejected` (`CAPABILITY_CONTRACT_DRIFT`). Only non-self-reported evidence from a trusted `evidence.producer` matching current `accepted_source_revision`, `contract_revision`, `operation_name`, `auth_scope`, and `independent_readback_verified = true` can establish `currently_verified`.
- **Composite consequence closure (`CompositeConsequenceState`)**:
  - `prepared`: authorized and prestate-eligible, `effect_established = false`, `goal_completed = false`.
  - `observed`: owner poststate confirmed and independent readback verified, `goal_completed = true`.
  - `held`: containment preserved (`containment_preserved = true`, `goal_completed = false`) across prestate drift (`stale`), shared-capacity collision (`failed`), pending async consequence (`pending`), or severed ack / blocked blind replay (`uncertain`).
  - `compensated`: mutually supported corrective operation (`task.release`) verified by final owner readback while retaining `original_fault_retained` in evidence (`goal_completed = false`; compensation is not erasure).

## Reversible integration removal invariants (#1704)

- **Preview purity:** `decapod integration preview` never creates `.lock`, `-wal`,
  `-shm`, session, Git, or temporary files in the repository or `XDG_CONFIG_HOME`.
- **Ownership requirement:** Filename resemblance or body similarity without
  ownership evidence never authorizes deletion.
- **Fail-closed custody and symlink boundaries:** Any active todo lease,
  `authoring_binding`, registered/non-empty workspace directory, held storage
  or workspace lease lock, symlink component, or corrupt manifest aborts
  removal before any mutation.
- **Idempotence:** Repeating `remove --authorize` after removal or interruption
  preserves the restoration manifest and converges cleanly; repeating `restore`
  on already-restored matching files is a no-op; `restore` refuses to overwrite
  divergent newly authored files.
- **Boundary separation:** Bounded integration removal never deletes
  `.decapod/data/`, `.decapod/governance.json`, `*.bak`, or global credentials.

## Reflection, progress and authority

Distinct recorded human questions and spec-review decisions retain distinct
challenge identities. Resolving one through the existing plan surface does not
erase another pending human decision or imply authority to execute.
After a terminal disposition, even an exact replay of an earlier successful
submission returns the terminal guard. Historical idempotence cannot revive
permission or reset the lifetime round budget.

A source citation establishes current identity, not verified understanding or
passing tests. Source-bound removal of a challenge or strict scope narrowing is
observable structural progress. Different prose or arbitrary citations are not.
Plan constraints and existing human decision gates retain their binding meaning;
mentor ADR heuristics cannot create policy. `proceed` clears only reflection.
Exact retries do not write or consume rounds; stale tokens, conflicting reuse,
changed custody and stale evidence preserve state. Relevant source changes
invalidate conclusions without renewing the budget.
Routine plan approval and measured phase/gate progress preserve the reflective
contract projection; they remain separately enforced execution/proof state.
Changing governing definitions still invalidates convergence.
Stagnation terminates in round two; unresolved progress exhausts round three.
Reinitializing or editing
the plan cannot erase that journal. A terminal stop requires a new governed
workstream. Superseded/deprecated federation records remain historical;
disputed records require judgment; inferred/imported records remain proposals,
regardless of an informal accepted tag.

## Semantics Overview

Decapod gives intent, coordination, execution, evidence, and publication distinct
meanings. A successful transition in one does not silently establish the others.
The product's durable records must preserve those distinctions across agents,
processes, and retries.

## Authority and interpretation

The human request and explicit clarifications establish request meaning. The
agent's plan and living specifications record its interpretation. Configuration
and recognized project overrides define local governance inputs. Decapod
resolves and checks these inputs through its supported interfaces.

Workspace isolation changes where work executes. It does not erase the prompt.
A missing local todo projection is a coordination discrepancy; it neither
invalidates clear intent nor grants ownership. Recovery must establish the
required coordination and execution gates before work continues.

Generated attestations, manifests, capsules, and receipts report bounded facts
about their inputs and operations. They do not independently establish the
semantic correctness of authored prose.

## Governed transitions

Decapod is not an agent workflow engine. A harness chooses what to attempt, an
agent performs the work, and Decapod decides whether that attempt is admissible
and whether the resulting claim is proven.

The judgments are `requested`, `admissible`, `rejected`, `attempted`,
`applied`, `validated`, `proven`, `failed`, `not_proven`, `stale`, and
`unknown`. `not_proven` means the declaration lacks sufficient evidence.
`failed` means the evidence shows the claim is false. `unknown` means the
canonical record is missing, incomplete, or corrupt. `stale` means the evidence
or authorization was bound to a different head, rules fingerprint, or verifier.

A coordination status of `done` does not prove the work. The canonical
snapshot from `state.resolve` supplies the governing identity. A verification
row may describe that proof, but Decapod re-derives the digest from the files
before it will call the claim proven. Recovery reads the
durable record and ignores progress notes. The same operation id and digest
replays without a second effect. A reused id with a different digest conflicts.
An authorization issued against one state is stale after that state changes.
Exclusive scope overlap, an expired lease, a forbidden path, a file-touch
overrun, and unproven prerequisites are rejected rather than scheduled around.

Verifier integrity is a separate judgment from a passing observation.
`judge_completion_with_verifier` keeps the ordinary completion judgment when no
isolation axis is required, and it does not read the envelope. When an axis is
required, a passing receipt becomes `proven` only if a `VerifierEnvelope` is
bound to the current head, rules fingerprint, and verifier, its
`canonical_input_hash` equals the completion evidence `inputs_hash`, and that
axis is `proven_excluded` by its own native trace or external observation with
a usable evidence reference. A source label alone is not proof. Evidence for
one axis does not establish another. A self-report, a harness name, an absent
source, or a trusted source without a usable reference leaves that axis
`unknown`. Observed inheritance with its own evidence reference is
`not_proven`, not `failed`. A missing or malformed subject digest is
`unknown`. A well-formed subject digest that differs from `inputs_hash` is
`not_proven`, because the governing identity still matches. Unknown isolation
stays `unknown`.

A runtime capability attestation is likewise evidence, not a harness identity.
`attest_capability` returns `unknown` for a self-report, a harness name, an
absent source, or a native or external source without a usable evidence
reference, even when the observed support says `proven`. A usable reference
bound to another governing identity is `stale`. A fresh usable reference keeps
`proven`, `unavailable`, or `unknown`. `unknown` is not `unavailable`, and
`stale` is not `unknown`. Decapod checks the reference and the identity. It
does not open the observation, and no harness adapter constructs these
attestations. The project capability registry is a different record.

`classify_blocker` reads the typed admission cause and an optional proof cause.
It does not read the reason string. An unknown judgment is not automatically
`state`. Verifier-integrity `unknown` is `verification`. An unknown judgment
with no typed cause records no blocker class. `capability_gap` names a
capability for a known class and is recorded on the existing transition trace.
It does not choose the next action. `inference` is the only class whose
provider is `frontier`. `admit_operation_surface` admits or rejects a mutation
from the operation class: `design.review` may write documentation and
`.decapod` evidence, `implementation` remains subject to scope admission, and
`publication` may not mutate files. An unknown class stays `unknown`.

## State Machines

A todo records the accepted work and its lifecycle. Task status, assignment,
ownership records, and lease state are related but separate fields. Claiming
a task establishes custody; it does not mean the task is complete or verified.
Exclusive claims reject a different active owner. Shared claims use explicit
secondary ownership rather than silently replacing the primary owner.

Material lifecycle mutations use revision-aware conditional updates and commit
required events atomically with state. A stale revision or lost ownership is a
conflict. It must not emit a successful mutation event. Reclaim and handoff
follow the lease and session rules rather than an agent's assumption that an
old owner has disappeared.

An active managed workspace binds a task, an agent, and an execution location.
Creation starts from a committed base and preserves unrelated source-checkout
changes. A task claim may succeed even if optional post-claim container
preparation fails; the response preserves the warning and the durable claim.
A retry must inspect the preparation receipt instead of launching a duplicate
container operation.

Cleanup requires verified ownership. Unknown directories, replaced directory
identities, symlinked paths, unresolved Git state, and unavailable creating
runtimes remain preserved. Timeout is uncertainty, not proof of absence.

## Current work and historical evidence

`.decapod/governance.json` records one active change and one current trajectory
for the workspace. Subagent work can be recorded as loops in that trajectory.
The document retains current-change checkpoints; Git retains accepted history.

A proven fresh branch boundary initializes the next change from the accepted
base, carrying durable policy and unresolved obligations forward. Repeating a
command, renaming a branch, or rebasing does not itself create new intent or
authorize erasing the journal. Explicit lifecycle recovery preserves evidence
before replacing inherited or malformed state.

Trajectory loop attempts have stable identities and contiguous attempt
numbers. A passing verification loop requires proof references; a failed one
requires feedback. Event and improvement loops record observations or proposals.
A proposal does not apply its requested mutation.

## Transition Contract

Trajectory checks use `passed`, `failed`, `partial`, and `unavailable`.
`no_checks_run` is a computed proof status. A completion claim with no checks
has an `unsupported` completion verdict. These records summarize supplied
evidence and do not authorize publication by themselves.

Workunits have the concrete states `DRAFT`, `EXECUTING`, `CLAIMED`, and
`VERIFIED`. The normal progression follows that order. `EXECUTING` may return
to `DRAFT`, and same-state transitions are supported. `CLAIMED` here describes
the workunit's proof lifecycle; it is not a replacement for todo ownership.

The transition to `VERIFIED` requires a nonempty proof plan, a passing result
for each planned gate, and a living-spec reference when that surface exists.
Completion evidence additionally binds the task, workunit, context capsule,
repository material, validation epoch, and referenced artifacts. Structural
integrity and hashes do not authenticate an unconfigured external producer.

A passing task-verification row is current only when its artifact binds the
same task ID and current nonnegative revision. Changing a completed task does
not erase historical proof or change its `done` row, but removes its eligibility
to appear complete or satisfy dependent work. Returning a task to a prior
lifecycle state does not restore earlier proof: prune advances revision, and
new completion/recapture must establish fresh custody. Legacy replay never
assigns a current revision to historical evidence whose revision provenance
cannot be reconstructed.

Obligation status is derived from current transitive dependencies, required
proofs, and a nonempty state-commit root. Stored `open` or `met` values cannot
substitute for those inputs. Cycles, missing dependencies, malformed proof
requirements, absent claims, expired proofs, and current contradictions cannot
produce `Met`. Completion attempts are identified by a recorded root; legacy
`met` rows are also rechecked. Unattempted open backlog is not a publication gate.

HealthEngine proof order uses numeric epoch seconds. Because timestamp ties do
not establish event order, any failure at the latest second dominates tied
passes; all tied passes must still satisfy their SLAs. Expiry remains inclusive
at the expiry second. A strictly newer passing event can recover from an older
failure. Unknown latest results, future or malformed timestamps, invalid SLAs,
and overflow cannot establish `VERIFIED`. An unorderable timestamp invalidates
the derivation instead of being discarded. Current claim/event evidence remains
authoritative regardless of `health_cache` contents or inspection history.

Full publication readiness concerns the exact workbranch candidate and accepted
target under the applicable current contract. CI-local success, project
prerequisite checks, branch push, task status, and provider observations each
have narrower meanings. Relevant source, target, policy, workflow, toolchain,
or epoch changes require current proof before publication.

## Events and replay

Canonical runtime events live in the datastore and expose stream, event ID,
timestamp, sequence, event type, payload, and actor through `core::events`.
Replay uses canonical stream sequence; bounded query pages preserve the full
required history rather than sampling it.

An identical event identity with identical semantic content is duplicate-safe
where the event contract permits it. Conflicting content under the same
identity fails visibly. A unique per-stream sequence prevents ambiguous replay.
Sequence normalization is transactional and must establish uniqueness before
committing.

Legacy JSONL and old store rows are imported through supported migrations.
Successfully retired inputs remain historical evidence and are not reread as
live authority. New conflicts or migration failures stop the affected operation;
they do not authorize direct database editing or a silent second store.

## Retry and recovery

Retry safety belongs to the specific operation. Decapod does not promise
exactly-once execution for arbitrary external commands.

Cloud task creation reserves an operation identity before remote mutation.
Resuming that operation preserves task and creation-event identity across
retries and agent handoff. A fresh identical request remains a new operation.
The original creation event retains its actor attribution.

An unknown submission outcome remains unknown through later authentication or
readback failures until an authorized exact creation-event receipt establishes
the result. Diagnostic operation status and current-attempt failure remain
separate. Recovery metadata excludes task text and credentials.

Local datastore locks are bounded, advisory, and released by the operating
system. Contention does not authorize deleting a lock or repairing the store.
Broker audit abandonment records that an incident was acknowledged while
preserving the original event and unknown mutation outcome; it does not undo
the operation or certify database health.

## Projections and optional observations

Spec refresh updates only supported generated material and preserves authored
prose. Refresh must reject a transformation that would lose authored content
before writing specs or the manifest. A fingerprint-only change cannot satisfy
the material authored-spec requirement.

## Failure reporting

Failures must preserve the violated condition, relevant state, and a supported
next action. Missing evidence, failed proof, stale evidence, unavailable access,
ownership conflict, and a human decision gate are different outcomes.
Recoverable failures leave work open for repair and revalidation. An
unsupported recovery path leaves a visible blocker.

## Invariants

- Each entity has an identified authority; generated views do not create a
  competing source of truth
- Supported mutations honor the applicable session, policy, ownership, and
  workspace gates
- Required lifecycle evidence commits with the corresponding state change
- Stale updates and conflicting event identities cannot become successful
  transitions
- Verification requires its declared proof; an assertion or optional observation
  cannot satisfy a missing gate
- Current readiness is bound to its actual candidate, accepted target, and
  governing inputs
- Recovery preserves original evidence and user work when ownership or outcome
  cannot be established
- Invocations and owned subprocesses remain bounded; persistent state carries
  task continuity after they exit

## Fault-Detection Semantics (#1795)

`tests/governance_fault_detection_1795.rs` measures whether existing and
remediation tests force Decapod's shipped enforcement rules to act rather than
passing trivially. It does not weaken shipped `src/`, does not add a second
policy interpreter, and makes no general formal-soundness claim.

The suite inventories seven critical admission boundaries (`task_lease_custody`,
`accepted_policy_precedence`, `required_proof_producer_binding`,
`exact_candidate_base_freshness`, `approval_scope`, `retry_on_unknown`, and
`final_pr_eligibility`), mapping each to an existing kernel rule, test, and
lawful acceptance control. In an isolated temporary copy of the repository, one
bounded fault is injected per rule across five rules covering the required
attack classes:

1. `RULE-PROOF-001` (`src/decapod/core/workunit.rs::validate_verified_manifest`):
   dropping the `WORKUNIT_CHECKPOINT_REQUIRED` check against manually declared
   `Verified` manifests is detected by
   `workunit_publish_gate::publish_gate_rejects_manually_declared_verified_passes`.
2. `RULE-FRESHNESS-002` (`src/decapod/core/workspace.rs::verify_validation_artifacts_for_publish`):
   ignoring stale `validation_epoch` / `repo_signal_fingerprint` /
   `decapod_release` checks is detected by
   `core::workspace::publication::tests::current_receipt_accepts_proof_commit_but_rejects_stale_code_epoch_task_and_revision`.
3. `RULE-POLICY-003` (`src/decapod/core/readiness_profile.rs::required_source_catalog_with_executor`):
   relaxing `reviewed_workflow_digests` and `carrier_files` checks when
   `reviewed_sources_digest` is recomputed to match altered files is detected by
   `core::readiness_profile::tests::accepted_executor_never_authorizes_changed_candidate_workflows_or_carriers`.
4. `RULE-CUSTODY-004` (`src/decapod/core/todo.rs::renew_claim_lease`):
   bypassing `fleet_coord::lease_allows_reclaim` on expired-lease renewal
   initially **survived** the unchanged existing suite (`plugins_todo_tests`)
   because prior tests exercised cross-agent reclaim rather than same-owner
   `todo renew` after expiry.
   `expired_lease_renew_negative_and_positive_fixture_against_shipped_binary`
   and the isolated faulted-binary check exercise real CLI `todo claim
   --lease-seconds 1` -> expiry -> `todo renew`, proving active leases renew
   (`status = "ok"`, `lease_lifecycle = "extended"`, `lease_generation = 2`)
   while expired leases are rejected (`status = "conflict"`,
   `lease_state = "expired"`) and catching the injected fault.
5. `RULE-RETRY-005` (`src/decapod/core/group_broker.rs::execute_request`):
   skipping `dedupe_lookup` so an `UNKNOWN` receipt blindly re-executes is
   detected by
   `core::group_broker::tests::durable_started_receipt_prevents_reexecution_and_binds_caller`.

Every fault execution classifies outcomes strictly into `detected`, `survived`,
`unexercised`, `build_invalid`, and `equivalent_fault`. Missing, filtered-out,
aborted (`0` executed tests), or uncompiled (`build_invalid`) runs and no-op
patches (`equivalent_fault`) are never counted as `detected`. The resulting
versioned JSON report (`schema_version = "1.0.0"`,
`kind = "governance_fault_detection_report"`) is emitted to
`target/governance-fault-detection/report-1795.json` (or
`$GOVERNANCE_FAULT_REPORT_PATH`).

## PR1663 integrated storage behavior

Keep lossless decoded event and task projection semantics across compaction, v1/v2 journals and self-contained transfers. A changed encoding or schema never grants task ownership, publication authority or successful proof; current evidence remains bound to its actual candidate and accepted target.

## Shared-State Transition Semantics (#1247)

Decapod enforces single-writer custody, atomic task+event commits, and fail-closed proof/cloud boundaries across both local SQLite (`src/decapod/core/todo.rs`, `src/decapod/core/authoring.rs`, `src/decapod/core/task_journal.rs`) and Dactyl/Propodus HTTP storage (`src/decapod/core/dactyl_todo.rs`, `src/decapod/core/cloud_todo_operation.rs`):

1. **Single-winner exclusive arbitration and shared-claim policy:** Concurrent exclusive claims (`claim_task_with_lease`, `DactylTodoStore::claim_task`) admit at most one durable primary assignee (`tasks.assigned_to` / `task_owners` `claim_type = 'primary'`), returning inspectable conflict/contention outcomes to all losing contenders without emitting phantom claim events. Shared claims (`ClaimMode::Shared`) preserve the primary owner and require verified trust (or an explicit `[governance].allow_basic_shared_claims` main-repo policy digest).
2. **Monotonic fencing, stale custody, and strict session enforcement:** Exclusive custody advances monotonic `lease_generation` and `tasks.revision` fences across expiry/reclaim, ABA re-claim, owner/recovery handoffs (`handoff_task_as` / `todo.handoff` policy + exact-target bounded approval), and authoring bindings (`admit_authoring` / `check_authoring`). Expired, reclaimed, or handed-off fences fail closed (`stale_task_revision`, `not_assignee`, `AUTHORING_CUSTODY_STALE`), cross-task checkpoint substitution is rejected (`TASK_JOURNAL_CONFLICT` / `WORKUNIT_CHECKPOINT_REQUIRED`), and strict local/cloud session checks (`verify_strict_local_agent_session`, `CloudAuthStatus::Revoked`) refuse forged or revoked credentials.
3. **Atomic state + event commits and lost-ack reconciliation:**
   - Local SQLite executes `tasks` updates, `events` insertion, and `task_journal` checkpoints inside one transaction; `edit_task` returns early when `changed == 0` so missing task IDs never emit phantom `task.edit` events, and `claim_task_with_lease` / `renew_claim_lease` / `yield_claim_lease` / `add_task_owner` / `remove_task_owner` attribute journal/owner records to the actual acting agent rather than `"decapod"`.
   - `DactylTodoStore::operation_timestamp` uses a per-process monotonic `AtomicU64` nanosecond floor, and `DactylTodoStore::atomic_mutation` requires both `tasks.updated_at == event_params.event_ts` and an `event_type`-scoped static SQL post-condition inside the `INSERT INTO events ... WHERE EXISTS (...)` guard so a losing concurrent write cannot emit a phantom event while remaining statically provable by `gatekeeper::sql_context`.
   - Cloud operations distinguish `Outcome::BlockedBeforeSubmit` (no server write) from `Outcome::OutcomeUnknown` (dispatched batch whose ack/reconcile outcome is uncertain), prohibit unproved auto-replay or payload mutation under an existing `operation_id` (`OperationRecord::new`), and reconcile same-ID retries via event lookup without executing a second write.
4. **Proof and validation binding:** `judge_completion`, `judge_stored_verification`, `WorkUnitManifest`, and `get_work_claim` bind completion and publication to exact candidate commit SHA (`canonical_head` / `head`), `rules_fingerprint`, `verifier`, reconstructed `file_artifacts` + `receipt_hash`, `task_revision`, `accepted_target`, and checkpoint material. Advancing `HEAD`, altering `rules_fingerprint`, or materially editing a completed task transitions proof to `Stale` / `Blocked` while preserving readable historical `proof_refs` and event records.
5. **Cloud fail-closed boundary (no local fallback) and hosted boundary:** Cloud authorization denials (`401`/`403`) and transport/provider unavailability (`503` or unreachable endpoint) fail closed in `run_cloud_todo_command_with_store` without creating or mutating local `.decapod/data/{decapod,todo}.db`. Conformance suite `tests/shared_state_semantics_1247.rs` verifies all five invariants against local SQLite and mock/denial Dactyl HTTP boundaries; live hosted Propodus Postgres execution remains externally bounded when hosted credentials and live Propodus endpoints are absent.

## Semantic Inventory, Relationship Bases, and Coordinate Semantics (#2277 Phase 1)

1. **Per-field authority boundaries on mixed-semantics tables:** Tables carrying heterogeneous authority (`meta` by namespace, `agents` trust/category claims vs transient presence/advisory expertise, `tasks` fencing/revision/authored refs vs converged tags, `task_verification` proof plans/artifacts vs non-proof `last_verified_status` flag, `request_dedupe` authoritative receipts/witnesses/taints vs advisory `retry_after_ms_hint`, and `events` immutable `(stream, seq)` stream identity vs non-ordering wall-clock `ts`) declare explicit per-field authority classes in `docs/datastore-v2/logical_contract_v1.json`.
2. **Coordinate systems and non-authoritative clocks/rowids:** Event ordering is governed strictly by `(stream, seq)` within a repository (`idx_events_stream_seq_unique`); identical `seq` values across distinct streams are lawful, while equal/out-of-order RFC3339 wall clocks and gapped SQLite rowids never reorder or invalidate stream history. Task mutation fencing uses monotonic `tasks.revision` CAS and `lease_generation` epochs; `nodes.{effective_from,effective_to}` remains strictly advisory.
3. **Relationship bases, cycles, and anti-conflation rules:** Relationships are classified across `explicit_fk`, `validated_ref`, `recorded_assertion`, `advisory_link`, and `witnessed_effect`. Authored `tasks.depends_on` (`recorded_assertion`, preserving unresolved future/historical IDs) remains distinct from FK-resolved `task_dependencies` (`explicit_fk`); authoritative `obligation_edges` (`explicit_fk`) remains distinct from advisory `node_edges` (`advisory_link`); secondary `task_owners` rows never grant primary custody held on `tasks.assigned_to`; cycles in `obligation_edges` and `node_edges` are admitted in storage without infinite traversal or authority elevation; orphaned historical references and legacy records missing `provenance` are preserved losslessly without fabricating targets or proof; revoked/expired `approvals`, abandoned `decisions`, and stale `health_cache` rows never confer active proof; cross-namespace and cross-repository auto-linking are forbidden.

## Cross-Principal Peer Collaboration & Composed Reconciliation Semantics (#2681)

1. **Non-authoritative proposal & discovery semantics (`src/decapod/core/peer_collaboration.rs`):** `ScopedPeerRequest` (`peer.request.propose`) and `peer.request.list` are strictly advisory coordination surfaces persisted in `events::TODO`. Every proposal enforces `publication_rights.can_publish == false` and `PeerProposalNonAuthorityInvariants::all_strictly_false()` (`creates_custody`, `rewrites_intent`, `grants_authority`, `satisfies_check`, `widens_scope` all `false`). A peer discovering an open request claims complementary work strictly under its own independent custody/grant; once withdrawn (`peer.request.withdraw`), `verify_peer_request_active_for_claim` fails closed with `PEER_REQUEST_WITHDRAWN`.
2. **Monotonic delegation revocation semantics (`src/decapod/core/effective_grant.rs`):** Persisting `task.delegation.revoke` via `record_delegation_revocation_on_conn` immediately fences both the revoked task and all descendant tasks (`GrantDecision::Denied` with `GrantRejectionReason::DelegationRevoked`) across `evaluate_effective_grant`, `enforce_task_operation_if_delegated`, and subsequent `record_delegation_policy_on_conn` sub-delegations.
3. **Concurrent gap deduplication and uncertainty preservation:** `reconcile_gap_proposals` deterministically groups concurrent peer proposals by normalized `gap_key`, merging identical proposals into `DuplicateMerged` while preserving all `proposer_actors`, `principals`, and `evidence_refs`, classifying distinct conflicting stances as `ConflictExplicitUncertainty` (`uncertainty_preserved = true`), and keeping `rewrote_accepted_intent = false` and `granted_authority = false`.
4. **Composed integration verification, required-result completeness, & impossibility downgrade semantics (`#2681`, `#2895`):** `evaluate_composed_integration` rejects any candidate whose composed checks fail, are missing, carry stale `(commit_sha, tree_sha)` bindings, or omit any accepted criterion behavior even when all peer local checks are green (`local_checks_alone_discharged = false`, `hidden_oracle_used = false`, `manager_role_required = false`). When accepted criteria declare `required_results`, the expected set is bound to accepted intent (so omitting a result, supplying duplicates, submitting optional results, or submitting unauthorized `IntentResultAmendment` attempts cannot shrink the set), superseded or stale contributions cannot satisfy an obligation, conflicting active results require an authorized replacement (`supersedes_head_sha` + `authorized_replacement_ref`) or explicit `ResultConflictResolution`, submission order leaves the decision and `verdict_digest` unchanged, and behavior-only criteria with empty `required_results` remain backward compatible. `evaluate_impossibility_claim` downgrades unsubstantiated peer impossibility assertions to `KnowledgeStatus::ReportedByOtherActor` (`DowngradedToHypothesis`), persists substantiated falsifier/missing-authority blockers as `DurableExplicitBlocked` (`peer.obligation.blocked`), and keeps `discharges_obligation = false` and `obligation_remains_unresolved = true` across cold session replacement (`recover_peer_collaboration_state`).

<!-- decapod:capability-overlay:background-processing:start -->

Generated capability obligations: `background-processing` is declared for this project. These are decisions and proof requirements, not claims of implemented behavior. Resolve each against project source and tests; record unsupported or non-applicable mechanisms explicitly.

## Background Processing Semantics Overlay

### Retry Semantics
- Retry and backoff behavior MUST be selected and documented for each work class
- Poison-work handling MUST be selected and documented for each work class
- Retry MUST preserve the declared side-effect and idempotency semantics

### Idempotency
- Each job MUST declare whether it is idempotent, transactional, compensating, or otherwise duplicate-safe
- Deduplication or compensation mechanisms are project decisions and require proof
- Duplicate execution MUST follow the job's declared duplicate-handling semantics

### Poison Message Handling
- Document the actual terminal-failure behavior for exhausted or non-retryable work; a dead-letter queue is not implied
- If a dead-letter queue exists, document its monitoring, alerting, and ownership
- If manual replay is supported, document authorization and duplicate-side-effect proof; otherwise record the limitation
<!-- decapod:capability-overlay:background-processing:end -->

<!-- decapod:capability-overlay:persistent-state:start -->

Generated capability obligations: `persistent-state` is declared for this project. These are decisions and proof requirements, not claims of implemented behavior. Resolve each against project source and tests; record unsupported or non-applicable mechanisms explicitly.

## Persistent State Semantics Overlay

### Transaction Semantics
- Atomicity boundaries and any non-atomic operations MUST be declared with source and test evidence
- Document observed read-after-write behavior; do not infer consistency from a capability declaration
- Eventual consistency windows MUST be documented

### Migration Semantics
- Migration compatibility, any breaking changes, and their recovery path MUST be explicit and tested
- Migration rollback procedures MUST be documented
- Data integrity checks post-migration

### Recovery Semantics
- Document supported recovery mechanisms and evidence; point-in-time recovery is not implied by persistent-state
- Recovery objectives MUST be selected for the project and recorded as proof obligations
- Recovery test cadence MUST be selected for the project and recorded as a proof obligation
<!-- decapod:capability-overlay:persistent-state:end -->

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- State/schema/migration modules (45): `src/decapod/core/broker.rs`, `src/decapod/core/constitution_schema.rs`, `src/decapod/core/group_broker.rs`, `src/decapod/core/migration.rs`, `src/decapod/core/schemas.rs`, `src/decapod/core/sidecar_state.rs`, `src/decapod/core/sql/todo_one_shot_column_migration.sql`, `src/decapod/core/sql/todo_task_id_v15_migration.sql`, `src/decapod/core/state.rs`, `src/decapod/core/state_backend.rs`, `src/decapod/core/state_commit.rs`, `src/decapod/core/state_migrate.rs`, `src/decapod/core/state_runtime.rs`, `src/decapod/core/todo_state.rs`, `src/decapod/core/workunit.rs`, `tests/assets_schema_contract.rs`, (+29 more)
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `ddeff7bccda24e4ed306b7f699b9bf85e4e68dc23aed09d7c668a1175626b64a`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (14 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (44 files), `bindings/` (9 files), `docs/` (4 files), `examples/` (1 files), `packages/` (4 files), `src/` (389 files), `tests/` (407 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->
