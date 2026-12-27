## First-Class Embedded `decapod memoria` CLI & Embedded `memoria-core` Version Reporting

Guarantees that every `decapod` binary — including inside self-contained Darkmatter bundles — ships with Memoria knowledge operations built in directly via the acyclic pure-Rust `memoria-core` library (zero cyclic dependency on `memoria-ai`) and advertises its exact compiled `memoria-core` version across system and capability discovery surfaces:

- **Embedded `memoria-core` version & capability reporting (`src/decapod/core/memoria_cli.rs`, `src/decapod/core/rpc.rs`, `src/decapod/lib.rs`)**: Extends `decapod system version` with `--format {text,json}` (preserving backwards-compatible `Decapod version: <ver>\n` output in text mode while reporting `Embedded Memoria core: <ver>`, and emitting `version`, `memoria_core_version`, `memoria_core`, and `memoria` metadata in JSON mode with zero `.decapod/` writes) and adds `memoria_core_version`, `memoria` (`EmbeddedMemoriaInfo`), capability `memoria.embedded`, and subsystem `memoria` to `decapod capabilities --format json`.
- **First-class `decapod memoria` CLI entrypoint (`src/decapod/cli.rs`, `src/decapod/core/memoria_cli.rs`, `tests/memoria_cli_integration.rs`)**: Adds `decapod memoria {version|discover|schema|init|status|remember|recall|search|exec}` operating directly on repository-owned `.decapod/memoria/` (`RepoMemoriaStore`) or external Git-native Memoria stores (`--store <PATH>` / `MEMORIA_STORE` via `memoria_core::engine::MemoriaEngine`) without requiring a standalone `memoria` binary on `PATH`, while providing fail-closed, checkout-isolated transparent handoff (`decapod memoria exec -- <ARGS...>`) to a verified standalone `memoria` binary when installed.

- Tracked significant codebase files: 854 across `.config/` (1), `.github/` (14), `Cargo.lock/` (1), `Cargo.toml/` (1), `README.md/` (1), `assets/` (44), `bindings/` (9), `docs/` (3), `examples/` (1), `packages/` (4), `src/` (385), `tests/` (390)
- Core modules: 233 | Workflows: 12 | Integration targets: 263
<!-- decapod:codebase-contract:end -->

<!-- decapod:declared-capabilities:start -->

## Declared Capability Surfaces

These declarations select authoring and proof obligations; they do not attest implemented runtime guarantees.

- `agent-helper`
- `authentication`
- `authorization`
- `background-processing`
- `control-plane`
- `event-driven`
- `external-integrations`
- `governance-kernel`
- `persistent-state`
- `scheduled-jobs`

<!-- decapod:declared-capabilities:end -->

<!-- decapod:codebase-contract:start -->

## Codebase Contract Snapshot

- Tracked significant codebase files: 856 across `.config/` (1), `.github/` (14), `Cargo.lock/` (1), `Cargo.toml/` (1), `README.md/` (1), `assets/` (44), `bindings/` (9), `docs/` (3), `examples/` (1), `packages/` (4), `src/` (386), `tests/` (391)
- Core modules: 234 | Workflows: 12 | Integration targets: 264
<!-- decapod:codebase-contract:end -->

<!-- decapod:codebase-attestation:start -->

## Codebase Attestation

- Repository signal fingerprint: `b097b6eabe4a6c775cff7f273a3872814e39804b7aab5c74c753c1cffbb7fef2`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (14 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (44 files), `bindings/` (9 files), `docs/` (3 files), `examples/` (1 files), `packages/` (4 files), `src/` (386 files), `tests/` (391 files)
- Refreshed from the current codebase by `decapod rpc --op specs.refresh`
<!-- decapod:codebase-attestation:end -->

## Outcome-Implied Professional Responsibilities, Behavior-Relevant Proof & Authorized Delivery Endpoints (`#1981`, `#1982`, `#1983`, `#1367`)

Closes the end-to-end outcome-delivery gap when a principal issues a terse outcome request (such as `"roll the dice on the agy tui ux"` or a domain-specific improvement) without spelling out multi-step engineering, UX, verification, or Git delivery mechanics:

- **Domain-aware professional responsibility inference without prompt keyword gating (`#1981`, `src/decapod/core/professional_defaults.rs`, `src/decapod/lib.rs`)**: `compose_governing_request` preserves `original_request`, `task.title`, `task.description`, and accepted `clarifications` losslessly; `classify_task_profile` and `derive_professional_contract` infer cross-functional `DerivedProfessionalDuty` items (`ProductResearch`, `DesignUx`, `EngineeringQa`, `SecurityPrivacyDataOps`, `DocsSupport`, `CommercialOrg`) from domain context and affected paths without requiring literal `"fix"`, `"bug"`, or `"test"` keywords, keeping non-code business deliverables (`SourceBackedBusinessArtifact`) and spelling-only prose changes proportionate (`ProportionateProse`) while surfacing all `>5` duties across `infer orientation`, `govern plan status`, `rpc --op context.resolve`, and `govern workunit status`.
- **Outcome-relevant, non-vacuous, fresh evidence admission (`#1982`, `src/decapod/plan_governance.rs`, `src/decapod/core/professional_defaults.rs`)**: `refine_plan_duty` rejects dropping explicit human requests (`EXPLICIT_REQUEST_CANNOT_BE_DROPPED`), relabeling required duties as optional (`REQUIRED_TO_OPTIONAL_FORBIDDEN`), and unsupported N/A claims; `evaluate_duty_coverage` and `validate_plan_progress_at_root` reject `"green tests, broken UX"` (`REQUESTED_BEHAVIOR_UNCOVERED`), zero-collected/zero-assertion runs (`VACUOUS_OR_EMPTY_CHECK`), missing negative controls (`MISSING_NEGATIVE_CONTROL`), unobserved agent assertions (`UNOBSERVED_AGENT_SUMMARY_ONLY`), and stale candidate/target/policy bindings (`STALE_DUTY_EVIDENCE`) before promoting `PlanState::Done`.
- **Standing delivery endpoint resolution, readback-first uncertainty handling & docs alignment (`#1983`, `src/decapod/cli.rs`, `docs/agent/config-schema.md`, `docs/agent/repository-readiness.md`, `src/decapod/core/workunit.rs`)**: Resolves `AnalysisOnly`, `DraftOnly`, `PushOnly`, `PullRequest`, `DirectMerge`, `PullRequestThenMerge`, or `Cancelled` from accepted `.decapod/config.toml` (`[governance].main_merge` and `[governance].standing_pr_merge`), fails closed on candidate elevation (`POLICY_SELF_AUTHORIZATION_REJECTED`), advances `PrOpened` -> `QueuedForMerge` / `MergeRequested` -> `UnknownPendingReadback` (read-first with preserved `operation_id` and `pr_number`) -> `Merged` without redundant confirmation prompts, aligns `docs/agent/{config-schema,repository-readiness}.md`, and preserves all `>5` derived duties plus delivery endpoint/phase across `#1367` cold `workunit` continuation.

## Minimal Lawful Recovery Set for Compound Refusals (`#2011`)

When a governed operation fails due to multiple simultaneous unmet requirements (such as an expired task lease, a stale accepted-target read, and stale validation proof), Decapod returns a deterministic, bounded, ordered recovery plan under existing authority rather than a single misleading first fix, speculative `agent.init`, or repeated human reprompting.

- **Scope & non-goals**: Extends existing typed RPC errors (`src/decapod/core/rpc.rs`, `#1948`), effective grants (`src/decapod/core/effective_grant.rs`), obligation ledgers (`src/decapod/core/obligation_ledger.rs`), and workunit continuation without introducing a new planner, AI policy judge, persistent state store, or auto-approval path.
- **Guardrail**: A recovery recipe may narrow what the agent tries next; it never expands permissions, grants approval, bypasses a gate, or authorizes mutation (`grants_authority: false`, `authorizes_mutation: false`).
- **Rollout boundary**: Proof cases 1-5 (compound lease+target+proof closure, authority minimization + non-inferred human grants, uncertain post-send readback precedence over duplicate writes, 120-graph exhaustive oracle + mutation tests, and CLI zero-reprompt compound refusal shrinking) are implemented, verified in `tests/minimal_recovery_plan_2011.rs`, and released in `v0.170.0` (`#2011` closed).

## Bounded Executable Counterexample Verification Contract (#2010)

- **Falsifiable behavior admission (`src/decapod/core/counterexample.rs`, `src/decapod/core/validation_runtime.rs`, `tests/counterexample_admission_2010.rs`, `docs/counterexample-verification.md`)**: Adds the versioned (`1.0.0`) optional producer/consumer contract and `counterexample.evaluate` RPC for bounded executable counterexamples against explicitly accepted behavior requirements without introducing a new agent runtime, daemon, database, or cloud dependency. Distinguishes `confirmed_regression`, `preexisting`, `invalid_reproducer`, `inconclusive`, `environment_dependent`, and `unverified_hypothesis`, enforces Ed25519 runner signature + exact repository/worktree/tenant/task/plan/lease/candidate/base/requirement/policy binding + replay detection, emits bounded developer findings and offline SARIF `2.1.0` logs, keeps diagnostic output informational until required by accepted policy while preserving original proof plans, reports missing measured sandbox/VM/container containment honestly as `unsupported/not_run` (rejecting POSIX rlimits alone), and gates optional producer activation on the paired held-out benchmark (`decapod.counterexample-benchmark.v1`, released in `v0.170.0`, `#2010` closed).

## Released `v0.170.0` GHA-Only Publication & OfficialCli Quota Qualification (`#1069`, `#1070`, `#1398`, `#1573`, `#1890`)

- **Live release-binary verification**: Qualifies the published `v0.170.0` controller binary (`decapod-aarch64-apple-darwin.tar.xz`, `sha256:d069aa0070e38f7d37281d94e1b4450c020e8dcac5dfadb63301f9d453d40777`) on a fresh isolated workbranch against accepted `master` (`6fc80eae9`) using the GitHub Actions-only carrier (`validation_buildkite_preflights = false`, `validation_github_actions_preflights = true`) with authenticated `OfficialCli` ETag/304 quota pacing (`src/decapod/core/snapshot_provider/github_quota.rs`) and redundant polling reduction (`src/decapod/core/snapshot_provider/automatic.rs`), refreshing release-bound generated entrypoints, `Dockerfile.decapod`, and `.manifest.json` to `0.170.0`.

## Calibrated Claims, Honest Causal Attribution & Governing Question Continuity (`#2023`, `#2024`, `#2025`)

Decapod should help agents state what they know at the strength the evidence supports. A claim carries its knowledge status and the receipts that support it; a hypothesis becomes a fact only when new admissible evidence arrives. Causal explanations must respect chronology, scope, and the exact metric observed, and must say "cause unknown" when the decisive observation is missing. Long support threads keep the user's governing question in view across compression, handoff, and restart, so agents answer it, state their limits, or stop, instead of looping or drifting. The `#2010` held-out benchmark adds a measured gate: optional counterexample production is only worth enabling when it improves outcomes within an explicit budget.

- Tracked significant codebase files: 660 across `.config/` (1), `.github/` (11), `Cargo.lock/` (1), `Cargo.toml/` (1), `README.md/` (1), `assets/` (41), `bindings/` (9), `docs/` (3), `packages/` (4), `src/` (288), `tests/` (300)
- Core modules: 151 | Workflows: 9 | Integration targets: 183
- Repository signal fingerprint: `generated`
- Significant implementation surfaces: `.config/` (1 files), `.github/` (11 files), `Cargo.lock/` (1 files), `Cargo.toml/` (1 files), `README.md/` (1 files), `assets/` (41 files), `bindings/` (9 files), `docs/` (3 files), `packages/` (4 files), `src/` (288 files), `tests/` (300 files)

## Cloud contributor admission and interactive login

A repository administrator configures Cloud once and preauthorizes the repository’s contributors. An authorized contributor can clone it and start work with their own GitHub identity. A contributor who needs a grant is directed to their administrator.

## Carry the recorded request across continuation (#1367)

An agent resuming a task keeps the original request when its approved plan
and matching instruction lineage agree. A conflicting resume hint is
surfaced for the existing intent reconciliation flow.

## Task scope during an upstream merge

An agent can incorporate the accepted upstream branch during an owned task while the scope check continues to evaluate changes made by the task.

## Recover temporary GitHub artifact reads (#2076)

A transient read failure during source-proof collection can retry the exact
artifact within the original budget. The workflow attempt and proof remain
bound to the same candidate.

## Negotiate an implemented MCP revision (#2074)

An MCP client that offers a newer revision can continue when it supports the
server's newest implemented revision. A supported offer is echoed exactly.

## Task creation and provenance continuity

Decapod commits a local task and its original commitment together. Recovery establishes a missing commitment from durable source evidence while preserving the actual task history.

## Managed branch topics (#2075)

A task can keep its canonical branch subject while using an ordinary
hyphenated topic. Readiness still verifies the actual task and custody.

### Local session lease reconciliation

A Local task released by session expiry or explicit revocation loses its exclusive lease. Checkout-scoped expiry preserves the live claims of peer checkouts.

## Local advisory context freshness (#2051)

Local context expires at the next effective boundary of an in-scope
decision, preference, or lesson when that boundary comes before its
existing expiry. A calendar boundary preserves advisory status.

## Exclusive claim recovery through RPC (#2048)

An authenticated RPC caller can attempt an exclusive TODO claim and receive
the existing custody outcome. A denied claimant can use the scoped recovery
guidance to pursue complementary work under its own claim.

## Report verified draft publication (#1989)

A successful GitHub publication tells the caller when the verified pull request
is still a draft, so the caller can identify the next delivery step from the
publication result.

## Preserve governed work through temporary Cloud unavailability and recovery (#2163)

An already authorized Cloud repository preserves its committed Cloud backend,
repository identity, and valid session state across temporary service
unavailability, maintenance windows, and recovery. Temporary Cloud failure
never forces new enrollment, repeat purchase, project re-selection, silent
local SQLite fallback, or unsafe mutation replay. CLI and RPC diagnostics
distinguish resource limits, authorization/authentication denials, temporary
service unavailability and maintenance, retryable reads, state conflicts, and
unknown mutation outcomes requiring authoritative readback.

### Cloud account commands

Cloud organization administrators can inspect limits, enroll repositories, and read organization state through the existing CLI and RPC interfaces. Repository enrollment can hand the user to browser signup when the provider credential is absent.

## Machine-adjudicated repository contract transitions and elimination of ceremonial human gates (#2294, #1949)

Decapod enforces the foundational authority model across the autonomous engineering lifecycle: **session establishes operational authority, intent establishes purpose, custody establishes ownership of execution, trajectory establishes continuity, proof establishes admissibility, and the kernel enforces invariants.** No secondary mandatory human authorization layer (WebAuthn, Touch ID, passkeys, approval links, hand-signed receipts, manual CLI ceremonies, or Decapod-imposed maintainer PR-review ceremonies) sits inside the governed engineering loop. Repository proof contract transitions under `repo.pr-readiness.v1` are deterministically, non-circularly machine-adjudicated while preserving `#2043` independent accepted reference authority, exact-scope session custody, `#1776` kernel security invariants, and externally enforced access boundaries.

## Falsifiable, Outcome-First Engineering Doctrine and Targeted Constitution Retrieval (#2400)

Strengthens Decapod's embedded engineering Constitution (`assets/constitution.json`, v3.1.0, 241 nodes) across 11 existing doctrine and methodology nodes (`core/ENGINEERING_EXCELLENCE`, `core/METHODOLOGY`, `methodology/TESTING`, `methodology/QA`, `methodology/PRODUCT`, `methodology/ARCHITECTURE`, `methodology/KNOWLEDGE`, `methodology/MEMORY`, `methodology/METRICS`, `methodology/RELEASE_MANAGEMENT`, `methodology/RESEARCH_PRODUCTION`) without expanding kernel authority or adding unconditional ceremony:

- **Risk-first vertical slicing, behavioral contracts, and detector qualification**: Reconciles risk-first falsification, terse-prompt intent preservation (`#2036`, `#2053`), explicit state/transition/precondition/postcondition/invariant/liveness and observable-refusal modeling, compositional seam assurance (`#2147`, `#2380–#2382`), targeted mutation testing with full denominators, epistemic separation of assurance classes (`#2046`, `#880`), reusable evidence-backed lessons (`#2045`, `#2401`), and durable recovery into succinct existing sections.
- **Authority preservation & targeted retrieval qualification (`tests/constitution_doctrine_2400.rs`)**: Preserves all 14 canonical binding identities and `constitution_admission::validate`, keeps all 10 updated doctrine nodes `binding = "advisory"` with zero synthetic `enforcement`/`claims` fields, preserves the 3 canonical `workspace.ensure` mandates, and qualifies 5 targeted CLI retrieval fixtures (`terse feature`, `state machine`, `UI regression`, `interrupted task`, `cross-module change`) within existing budgets while excluding unrelated corpus noise.

## Optional post-proof assessment and team publication policy

Teams may opt into `[laya] mode = "advisory"` to inspect a current assessment
with its own disposition and provenance. Runtime unavailability and budget-based
omission preserve the completed deterministic proof result. Teams opt into `[laya] mode = "required"` with the reviewed model manifest and
private runtime registration. Current deterministic proof remains mandatory;
only an affirmative Laya decision may permit an already-authorized PR step.
Rejection, abstention and missing/stale evidence retain repair/revalidation
instructions. Assessment never grants merge or release authority.

## Darkmatter repository backend (#2397)

Name the hosted Decapod backend Darkmatter in configuration, onboarding, CLI guidance and documentation. Local workspaces retain the existing default.

## Recover documentation drift after a scheduled PR denial (#2073)

Scheduled documentation checks should measure drift from the accepted revision
even when an earlier sync branch has diverged. Report a clean result, an
apply-ready patch needing governed recovery, or a same-repository PR covering
the exact drift. Preserve the orphan branch and the ordinary PR review path.

## Verify release-manager replacement pushes (#2080)

Constitution Sync needs a complete verification result when the release
manager replaces a branch. The event's prior release, current release, and
accepted source history determine which commit range the check can use.

## Cloud sign-in priority in workspace status

A fresh Cloud checkout presents sign-in as the prerequisite to claiming a task or creating a governed worktree.

## Complete evaluation denominators and timeout preservation through required gates (#2415)

Evaluation aggregation, required eval gates, `decapod validate`, and publication readiness must never silently drop timed-out, malformed, missing, pending, or unavailable judge outcomes from cohort denominators. Every failed or unresolved judge execution is persisted with full run/variant/plan provenance and retry history before returning an error, and required eval gates fail closed across both standalone checkouts and linked Git worktrees until complete, verified cohort evidence satisfies the gate criteria.

## Horizon-1 Foundations: Remote Todo Parity, Zero-Config Discovery, and Intent Intake (#2445, #2458, #2464)

Three foundational open-source capabilities strengthen Decapod's local-and-remote portability, zero-friction repository onboarding, and external work-item traceability without expanding kernel authority or weakening fail-closed boundaries:

- **Remote Todo Metadata Parity & Read-Only Remote `observe.*` Bridge (`#2445`)**: Tasks persisted through the Dactyl remote datastore preserve the full task metadata contract (`ref`, `component`, `depends_on`, `blocks`, `intent_anchor`) losslessly instead of dropping fields on remote backends, fail closed when a remote schema lacks those columns, and allow `observe.*` projections to inspect remote tasks through a bounded, strictly read-only remote adapter seam that emits explicit `BackendUnavailable` or `ScopeMismatch` diagnostics rather than returning silent empty vectors or falling back to local SQLite.
- **Zero-Config Committed-Tree Repository Discovery (`#2458`)**: Teams evaluating or onboarding any Git repository can run `decapod discover` (or read-only RPC `observe.discover`) with zero prior initialization, zero filesystem mutation, zero network egress, and zero execution of repository code. Discovery emits a deterministic, revision-anchored inventory (`decapod.discover.v1`) of languages, build systems, package manifests, CI workflows, IaC/deployment definitions, database migrations, API specs, declared `.env.example` key names (never secret values), and baseline static CBOM cryptographic algorithm occurrences, alongside non-destructive bootstrap configuration suggestions and an initial `decapod.causal-graph.v1` baseline seed.
- **Human-in-a-Pipeline Intent Intake & External Ticket Binding (`#2464`)**: External work items from GitHub, Jira, Linear, GitLab, Shortcut, ServiceNow, or direct prompt digests (`prompt:<sha256>`) bind into Decapod tasks via a canonical `decapod.intent.intake.v1` envelope carried on the task's `ref` field across both Local SQLite and remote backends. Every intake request passes through the mandatory prompt-safety gate fail-closed before any task is created, and outward verified status projection (`decapod.intent.proof-projection.v1`) remains a strictly read-only, non-authoritative artifact that requires explicit human-controlled publication rather than automatic forge writes.

## Commit-Throughline Causal SDLC Evidence Graph and Native Zero-Write Inquisition Engine (#2446, #2447)

Elevates Decapod's read-only evidence layer into a unified, bounded, commit-anchored causal graph (`decapod.causal-graph.v1`) and a physically zero-write 5-query Inquisition Engine (`impact`, `coverage`, `root_cause`, `delivery_chain`, `handoff`) serving autonomous agents and human reviewers without introducing a competing authority or secondary daemon:

- **One kernel, zero competing authority**: Every read-only causal graph projection, external observation row, and inquisition receipt sets `grants_current_readiness = false` (`CHECK(grants_readiness = 0)` enforced in SQLite DDL for `causal_edges` and `external_observations`). Observations describe context and provenance; only `decapod validate` establishes publication readiness.
- **Dual-hash commit-throughline anchoring**: `RevisionAnchor` supports both 40-hex SHA-1 and 64-hex SHA-256 commit anchors alongside optional `branch` and `tag`, rejecting malformed, abbreviated, or all-zero SHAs fail-closed and marking unanchored external runtime signals explicitly as `unanchored_sha`.
- **Epistemic honesty and zero fabrication**: `inquisition.impact` surfaces `unmapped_changed_paths` and `STRUCTURAL_OBSERVATION_ABSENT` blind spots rather than certifying zero impact; `inquisition.coverage` partitions targets into 6 explicit epistemic buckets with exact integer denominators and zero synthetic summary percentages; `inquisition.root_cause` enforces temporal feasibility, scope/metric discipline, traceable warrants, and explicit `CauseUnknown` abstention on missing or contradictory evidence; `inquisition.delivery_chain` grades all 8 end-to-end custody links independently and pins `first_broken_link`; and `inquisition.handoff` emits a zero-transcript `PortableContextBundle` v2 carrying intent, commit anchor, verified claims, open obligations, structured ADR rejected alternatives, unresolved assumptions, `lesson -> regression_task` closures, and LCM summary handles.
- **Local-first zero-egress boundary**: `decapod observe ingest` and `observe.ingest` RPC persist bounded, secret-redacted external observations locally with zero network egress, while hosted remote backends fail closed without silent SQLite fallback (delegating remote transport to the v2 observation transport contract in `DecapodLabs/dactyl#201`).

## Zero-Plaintext Secret Custody, Provider-Neutral Infrastructure Extensions, and Post-Quantum Compliance Packs (#2449, #2450, #2454)

Establishes Decapod's open-source security, infrastructure-extension, and post-quantum compliance custody contracts without locking the kernel to any cloud vendor, legacy secret vault, or unverified self-attested readiness claim:

- **Zero-plaintext secret reference registry and ephemeral confined leases (`src/decapod/core/secret_registry.rs`, `#2449`)**: Enforces `INV-ZERO-PLAINTEXT-SECRETS` across `decapod.secret.ref.v1` metadata registries so repositories carry only opaque locators, component/IaC/workload bindings, rotation/expiry rules, and least-privilege lease policies while rejecting embedded credentials, DSNs, PEM private keys, JWTs, static tokens, and raw `value` fields fail-closed. Confined `ActionClass::CredentialAccess` leases require OS container or Seatbelt/Seccomp isolation, tag `"credential_material"` flow taint, deliver bytes strictly via `oci_tmpfs0400` (`/run/decapod-secrets/*`, mode `0400`) or private inherited FDs with volatile zeroization and RAII auto-revocation, and run `CanaryRedactor` over stdout/stderr and workspace diffs to emit `ConfinementDenialCode::SecretCanaryLeakedInOutput` / `SecretCanaryLeakedInWorkspace` plus immediate emergency revocation on match.
- **Provider-neutral infrastructure taxonomy, Universal Extension SDK, and governed delivery actions (`src/decapod/core/infra_taxonomy.rs`, `src/decapod/core/extension_sdk.rs`, `#2450`)**: Defines `decapod.infra.graph.v1` (8 canonical zero-secret primitives across compute, datastore, queue, edge/CDN, network, identity, secret-store, observability, and CI/CD anchored to dual-hash Git revisions), `decapod.infra.delta.v1`, `decapod.delivery-state.v1`, `decapod.release-train.v1`, and `decapod.delivery.action.v1` requiring `EnforcementMode::Enforced`, commit-anchored `decapod validate` proof, explicit approval, and independent post-action readback for `DeliveryRollback`, `FeatureFlagKillSwitch`, `SecretRotationTrigger`, and `ReleaseTrainPromote`. Ships `decapod.extension-manifest.v1`, `decapod.plugin.rpc.v1`, `wasm32-wasip2` and scrubbed stdio carrier contracts, default-deny HTTPS egress, unconditional `grants_readiness: false`, open Tier-1/Tier-2 read-only reference fixtures, and the `decapod ext verify` adversarial conformance harness.
- **Post-Quantum crypto-agility, zero-write CBOM, and offline Merkle compliance packs (`src/decapod/core/crypto_agility.rs`, `src/decapod/core/compliance_pack.rs`, `#2454`)**: Adds explicit `(sig_alg, hash_alg, kem_alg)` `decapod.crypto-agility.v1` descriptors across receipts, `org_overlay.rs`, `proof_carrier.rs`, `cloud_dpop.rs`, and extension manifests, native dual-hash Git commit anchors (`sha1` 40-hex and `sha256` 64-hex), pure-Rust NIST FIPS 202 `sha3_256`, hybrid classical + NIST FIPS 203/204/205 custody envelopes with an honest `PqSignatureBackend` boundary, deterministic zero-write `decapod.cbom.v1` repository posture inventory, and offline-verifiable RFC-6962-style Merkle `decapod.compliance_pack.v1` bundles across `soc2.v1`, `iso27001.v1`, `hipaa.v1`, `dora.v1`, and `eu_ai_act.v1` preserving truthful 5-state control verdicts (`satisfied | partial | unsatisfied | unobserved | not_applicable`) without fabricating satisfied controls on missing evidence.

## Federated Repo-Group Inquisition, Repo-Local Supply-Chain Provenance, Heterogeneous Agent Fleet Custody, and Tri-Mode Delivery Execution (#2448, #2451, #2455, #2457)

Extends Decapod's open-source local-first governance kernel across four cohesive multi-repository, supply-chain, workforce, and delivery boundaries while preserving strict per-repository custody and zero self-certification:

- **Federated Repository Groups & Cross-Repo Inquisition (`#2448`, `src/decapod/core/federation_group.rs`, `src/decapod/plugins/federation.rs`)**: Introduces deterministic TOML/JSON `decapod.federation.group.v1` manifests (with optional offline Ed25519-signed bundle parity), zero-egress read-only local discovery capturing independent per-repo `(repo_id, commit_sha, hash_alg, branch, tag, tree_sha)` watermarks with `atomic_global_snapshot: false` and explicit `unobserved`/`stale` disclosures, bounded `<= 4` hop read-only projections (`observe.group.convergence`, `observe.group.blast_radius`, `observe.group.lineage`), canonical `xrepo:<canonical_repo_id>:<kind>:<id>[@<sha256>]` provenance refs, and non-spoofing `CrossRepoReceiptRef` verification (`grants_downstream_readiness: false`).
- **Repo-Local Supply-Chain SBOM, Provenance & Runtime-Digest Verification (`#2451`, `src/decapod/core/supply_chain.rs`, `src/decapod/core/validate.rs`)**: Introduces zero-egress static inventory over `Cargo.lock`, `go.sum`, `package-lock.json`, and `Dockerfile` pins (`supply_chain.sbom.v1`), SLSA/in-toto/Sigstore + `KernelExecutionWitness` envelope verification (`supply_chain.provenance.v1`), runtime-digest verification (`supply_chain.runtime_digest.v1` / `supply_chain.runtime_binding.v1`) enforcing a non-collapsing 7-state taxonomy (`unverified_source_only`, `lockfile_sbom_only`, `build_witnessed`, `slsa_cosign_verified`, `runtime_digest_matched`, `runtime_drift_detected`, `runtime_unobserved`), bounded `<= 256 KiB` observation units (`observe.supply_chain`), and opt-in `.decapod/config.toml` `[supply_chain]` validation gates.
- **Heterogeneous Agent Fleet Custody, Drift Receipts, Dispute Arena & Zero-Transcript Handoffs (`#2455`, `src/decapod/core/fleet_workforce.rs`)**: Introduces harness-agnostic `FleetPresence` projections (`decapod.fleet-projection.v1`), explicit `ContextCapsuleDriftReceipt` (`decapod.context-capsule-drift.v1`) detection across base-commit, living-spec, policy, and interface changes, an anti-flattening `FleetDispute` arena preserving all conflicting claims/leases/counterexamples until independent execution or scoped human adjudication, bounded `<= 256 KiB` zero-transcript `decapod.handoff-envelope.v2` compilation/verification with atomic `Yielded` lease-generation fencing and narrowed `DelegationGrant`, and proposal-only `decapod.postmortem.v1` generation.
- **Tri-Mode Delivery Policy, Lifecycle Hooks & BYO-Tooling Executor Contract (`#2457`, `src/decapod/core/delivery_execution.rs`)**: Introduces `decapod.delivery.policy.v1` supporting fail-closed `observe_only` default (`DELIVERY_EXECUTION_DISABLED`), `operator_governed_execute` (authorized RBAC/step-up human operators + unexpired exact-SHA `decapod validate` proof + `action.admit`), and `autonomous_hook_delivery` (signed idempotent `decapod.delivery-hook.v1` envelopes with instant kill-switch fallback to `observe_only`), alongside the provider-neutral 5-verb BYO executor contract (`decapod.delivery.executor.v1`: `observe`, `plan`, `execute`, `abort_or_rollback`, `readback`), ambient secret scrubbing, fail-closed `unknown_outcome` readback reconciliation, and hash-chained `decapod.delivery.receipt.v1` ledgers (`grants_readiness: false`).

## Verification Depth Envelopes, Data Governance & Neutral Metering, Principal Identity/Authz, and Evidence-Backed Maturity Scorecards (#2452, #2453, #2456, #2459)

Extends Decapod's open-source local-first governance kernel with four decoupled, zero-write read/verify contracts that replace subjective self-reported engineering checklists and opaque binary pass/fail signals with deterministic, exact-integer, cryptographically digested proofs without weakening `decapod validate`'s exclusive ownership of publication readiness (`grants_readiness: false`):

- **Verification depth envelopes & AI/ML artifact lineage gates (`src/decapod/core/verification_envelopes.rs`, `#2452`)**: Adds `decapod.verification-envelope.v1` spanning exact-integer flakiness budgets (`verify_envelope.flakiness.v1` with retry anti-masking `flaky_pass_on_retry` and Wilson 95% CI commit-correlation classification), mutation/fuzz depth (`verify_envelope.mutation_fuzz.v1`), hardware-pinned statistical performance regressions (`verify_envelope.perf.v1`), and 5-state non-collapsing Chaos/DR freshness (`verify_envelope.chaos_dr.v1`: `Verified | Stale | Failing | Unobserved | NotApplicable`). Adds `decapod.ai-lineage.v1` anchoring models, prompts, datasets, vector indexes, agent workflows, and eval cohorts to commit SHAs and SHA-256 digests while forbidding silent model routing (`silent_model_routing: false`), auto-promotion (`auto_promotion_enabled: false`), mutable floating tags, stale vector indexes, and authoritative LLM-as-judge promotion (`KnowledgeStatus::InferredHypothesized`).
- **Schema-evolution proofs, metadata-only PII/egress governance & neutral commit-correlated resource metering (`src/decapod/core/data_metering.rs`, `#2453`)**: Adds static compatibility classification for SQL, Protobuf, OpenAPI 3.x, JSON Schema, and GraphQL diffs (`AdditiveSafe | BreakingWireOrLock | UnknownRequiresReview`) with fail-closed approval/backup/expand-contract obligations; metadata-only `.decapod/data-catalog.toml` / `[data_governance]` PII classification and sink/egress taint auditing (`data_lineage.privacy_map.v1`, `row_sampling_performed: false`); and vendor-neutral exact-integer (`u64`/`u128`, zero floats, zero commercial pricing) commit-correlated resource metering (`decapod.resource-metering.v1`) ingesting FOCUS 1.0 usage feeds while preserving `Measured | EmptyDenominator | Incomplete | Unobserved` honestly.
- **Human & Non-Human principal contract, compositional RBAC/ABAC/ReBAC & bidirectional federation (`src/decapod/core/principal_authz.rs`, `#2456`)**: Differentiates `Human` (federated IdP/SCIM, local developer, external auditor) vs `NonHumanAgent` vs `Workload` principals (`decapod.principal.v1`) enforcing `zero_static_keys: true`, short-lived leases, monotonic revocation epoch fencing across delegating humans, compositional fail-closed default-deny `RBAC + ABAC + ReBAC` evaluation (`Allow | Deny | AbstainRequiresAuthority`) with peer-approved JIT/break-glass elevation and separation of duties, plus zero-secret bidirectional OIDC/SAML/SPIFFE/X.509 federation claim validation (`decapod.federation.claims.v1`).
- **Evidence-backed engineering maturity scorecards & declarative rubrics (`src/decapod/core/scorecard.rs`, `#2459`)**: Evaluates declarative 7-domain production-readiness rubrics (`decapod.scorecard-rubric.v1` -> `decapod.scorecard.v1`) strictly from cryptographically digested observed evidence with exact integer ratios (`pass/total`, `"unobserved (0/0)"` with zero synthetic percentages on empty denominators), strict min-tier group ceiling (`Failing < Unobserved < Bronze < Silver < Gold < Platinum`), zero repository mutations, and advisory-only `grants_readiness: false`.

## Pre-Merge Counterfactual Simulation, Policy-Bounded Autonomous Maintenance, Formal Proof Lane, and 30-Year PQ Archival Custody (#2460, #2461, #2462, #2463)

Completes Decapod's open-source 24m–36m roadmap with four deterministic, local-first governance kernels that preserve strict epistemic honesty, zero-bypass validation authority, and offline verifiability:

- **Pre-merge counterfactual impact & what-if simulation (`#2460`, `src/decapod/core/counterfactual_sim.rs`)**: Enables engineers and agents to simulate proposed diffs, SQL migrations, IaC edits, secret/IAM changes, and dependency bumps over physically zero-write snapshots (`decapod observe simulate`, RPC `inquisition.simulate`) without mutating working trees, Git refs, or `.decapod/data`. Every `decapod.simulation-report.v1` output is explicitly labeled `CounterfactualEstimate` (`authoritative: false`, `grants_readiness: false`, `bypasses_decapod_validate: false`, `mutates_repository: false`) with integer basis-point scores/bounds and mandatory `unobserved_disclosures`.
- **Policy-bounded autonomous maintenance programs (`#2461`, `src/decapod/core/maintenance_program.rs`)**: Defines declarative `decapod.maintenance-program.v1` contracts and fail-closed policy evaluation (`decapod govern maintenance`, RPC `maintenance.evaluate`) across `CveRemediation`, `FlakyTestQuarantineAndFix`, `IacDriftReconciliation`, and `PqCryptoMigration`. Enforces exact-integer `u64`/`u128` budgets, canonical repository-relative path allowlists, monotonic retry ceilings, consecutive-failure and stale-baseline circuit breakers, complete causal lineage, mandatory `decapod validate` proof gates, and the non-negotiable `auto_merged: false` invariant.
- **Formal verification & machine-checked proof lane (`#2462`, `src/decapod/core/formal_proof.rs`)**: Elevates machine-checked formal proofs (`Kani`, `TLA+`, `Verus`, `Lean`, and `PropertySymbolic` backends under `VerifyLaneClass::FormalProof`) to canonical `decapod.formal-proof.v1` proof carriers anchored to `(repo_id, commit_sha, hash_alg)` and guarded-file SHA-256 digests (`decapod govern formal verify`, RPC `verify.lane.formal`). Enforces 5-way `FormalVerificationOutcome` honesty (`Unproven`, `CounterexampleFound`, `ProofObligationDischarged`, `SolverTimeout`, `SolverUnavailable`), automatic invalidation to `Unproven` when guarded files drift, and deterministic counterexample ingestion into `core::counterexample::BoundedCounterexampleInput` without bundling external solver binaries.
- **Federated post-quantum attestation exchange & 30-year archival custody sealing (`#2463`, `src/decapod/core/pq_archival_seal.rs`)**: Establishes open, vendor-neutral `decapod.federated-attestation.v1` selective-disclosure envelopes and `decapod.archival-seal.v1` custody seals (`decapod attest publish|verify-upstream|renew`, RPC `attest.verify_upstream`) combining native offline `Ed25519` (`ring`) verification, NIST FIPS 203/204/205 (`ML-KEM`, `ML-DSA`, `SLH-DSA`) hybrid custody descriptors, dual Git SHA-1/SHA-256 commit anchors, selective-disclosure Merkle roots, and append-only hash-chained archival renewals across 10–30+ year horizons without rewriting `genesis_payload_sha256`.

## Full-Payload, Session-Bound Ed25519 DPoP Request Signing & Dactyl Transport Handoff (#2041)
Extends Decapod's enrolled per-device Ed25519 DPoP signer, host container signer broker, deterministic request verifier, and Decapod-to-Dactyl transport boundary so every protected Cloud request carries one fresh cryptographic proof bound to the active human-authenticated device session and the exact finalized outbound HTTP request, with zero static client secrets and zero new Cargo dependencies:
- **Full finalized request binding (`src/decapod/core/cloud_dpop.rs`, `DpopRequestIntegrity`)**: Preserves mandatory RFC 9449 DPoP claims (`htm`, `htu`, `ath`, `iat`, `jti`, `nonce`, `aud`) and adds the versioned `decapod_req` v1 application extension (`version: 1`, `target_sha256` covering canonical target + exact serialized query, `body_sha256` covering exact serialized outbound body bytes including empty bodies, and optional immutable repository `scope`), matching `dactyl-db 0.29.0` (`RequestProofIntegrity`, companion public contract Dactyl `#167`) byte-for-byte.
- **Least-authority local & container signing (`DeviceDpopSigner`, `ContainerBrokerDpopSigner`, `src/decapod/core/container_signer.rs`)**: Constrains signers to exact normalized origin, immutable repository scope, active session `ath`, and finalized `decapod_req` digests so neither agents nor containers can sign foreign origins, swap repository scopes, substitute another user's session token, or extract private key material.
- **Fail-closed anti-downgrade with preserved bootstrap & offline flows (`src/decapod/core/cloud_client.rs`, `src/decapod/core/cloud_proof.rs`, `src/decapod/core/dactyl.rs`)**: Refuses unsigned `Bearer` downgrade or silent fallback when targeting `FIRST_PARTY_CLOUD_ORIGIN` (`https://api.decapodlabs.ai`), active `dpc_at_` device sessions, or strict DPoP mode (`CloudAuthErrorCode::DeviceProofRequired`), while preserving existing working first-login OAuth/PKCE bootstrap routes and local/offline SQLite operation. Client and loopback wire tests verify Decapod→Dactyl proof construction and refusal semantics; independent hosted server enforcement remains separately scoped.

## Bounded Hosted-Runner Capacity Retry Recovery for GitHub Actions Preflights (#2069)
Preserves mandatory `Golden Vectors (macos-latest)` and all required platform checks while recovering deterministically when GitHub-hosted runner capacity cancels a queued job before any runner acquires it:
- **Strict unacquired-runner distinction (`src/decapod/core/snapshot_provider/github_artifacts.rs`, `src/decapod/core/snapshot_provider/automatic.rs`)**: Distinguishes unacquired GitHub-hosted capacity cancellations (`status == "completed"`, `conclusion == "cancelled"`, `runner_id == 0`/absent, empty `runner_name`, `0` executed steps, non-`self-hosted`) from genuine failures, post-acquisition cancellations (`runner_id != 0`, non-empty `runner_name`, or `steps.len() > 0`), and mixed failures containing any real failing or acquired-cancelled job. Only pure unacquired capacity attempts are eligible for bounded retry; genuine and mixed failures fail closed immediately without masking real test failures.
- **Exact-candidate bounded retry & fail-closed exhaustion (`src/decapod/core/snapshot_provider/read_authorization.rs`, `src/decapod/core/external_action.rs`, `src/decapod/core/validation_runtime/snapshot.rs`, `src/decapod/plugins/verify.rs`)**: Rechecks cancellation/deadline, accepted target (`STALE_ACCEPTED_BASE`), and remote candidate binding before every bounded backoff rerun (`DEFAULT_MAX_HOSTED_RUNNER_CAPACITY_RETRIES = 3`, ceiling `10`), issues a sealed exact-run `POST /actions/runs/{run_id}/rerun` under `ExternalCapability::PreflightRetry` so every attempt maintains single-attempt custody binding, persists complete attempt/queue-time custody (`github-runner-capacity-retries.json`), and fails closed with typed `HOSTED_RUNNER_CAPACITY_EXHAUSTED` and actionable `ValidationGuidance` when retries are exhausted—never admitting unexecuted jobs as passed.

## Two-Step CI `musl-publication` Timeout Admission (`#2487`, Step 1)
Prevents false CI cancellations on `ubuntu-latest` runners after `v0.194.0` compile-time growth without weakening any required check or bypassing Decapod's reviewed-workflow controller contract:
- **Step-1 controller admission (`src/decapod/core/readiness_profile.rs`, `tests/fixtures/ci_musl_timeout_2487.patch`, `src/decapod/core/readiness_profile/tests.rs`, `tests/source_ci_profile_policy.rs`)**: Admits the exact path-bound next-hop `.github/workflows/ci.yml` SHA-256 digest `MUSL_TIMEOUT_WORKFLOW_DIGEST` (`sha256:35d8a88dd14c6afeb76c58421a43e4be7fb1c96b16cba2cf25b51399fdaa86d6`) corresponding to raising `musl-publication` `timeout-minutes` from `20` to `40` while leaving `.github/workflows/ci.yml`, `assets/tools/source_ci_profile.rs`, and `.decapod/config.toml` untouched in Step 1. Preserves `ConsumerProof::Separate`, every required obligation, and fail-closed rejection on unreviewed workflows or mismatched paths; live Step-2 activation applies `tests/fixtures/ci_musl_timeout_2487.patch` and reconciles `proof.required_profile.reviewed_sources_digest` after this controller prerequisite ships.

## Knowledge Feedback Attribution, Pre-Truncation Conflict Preservation, and Scope Canonicalization (#2493)
Ensures that bounded knowledge retrieval and engineering lesson resolution never make uncertain guidance look settled, never misattribute result-set exposure as entry-level harm, and never let repeated scope labels outweigh independent project evidence:
- **Unified exposure-vs-feedback attribution (`src/decapod/plugins/knowledge.rs`)**: Both `resolve_context` and `resolve_applicable_lessons` apply one shared attribution rule (`apply_retrieval_feedback_event`). Empty, wildcard, or ambiguous multi-entry `used_ids` never fall back to `returned_ids` and instead remain tracked separately as `unattributed_feedback`. Repeated IDs within one event count once, out-of-result IDs absent from non-empty `returned_ids` are ignored, explicit per-item ratings (`item_ratings`) are preserved separately without double counting, legacy persisted feedback events replay cleanly without rewriting history, and two distinct explicitly attributed `hurt` events still trigger `negative_retrieval_bias` while feedback never elevates advisory records to repository policy.
- **Pre-truncation conflict detection, scope canonicalization, and strict byte bounds (`src/decapod/plugins/knowledge.rs`)**: `resolve_applicable_lessons` enforces status, provenance/secret safety, expiry, external-advisory opt-out, negative-scope, and path-boundary scope matching before ranking or conflict detection. Applicability scopes are canonicalized and deduplicated (`trim().to_ascii_lowercase()`) at both admission and read time so exact, whitespace-varied, case-varied, and legacy persisted duplicate scopes cannot inflate relevance scores or duplicate conflict entry IDs, while bare suffix-only filenames cannot spoof full paths. Conflicts across eligible active alternatives are computed before `max_results` and `max_capsule_bytes` trimming, advisory entries never veto binding `ApprovedPolicy`, serialized response size (including capped omitted diagnostics and compact conflicts) stays strictly within budget with explicit `coverage_incomplete` disclosure, and outputs remain invariant to insertion order.

## Protected Required-Case Regression Visibility and Immutable Observation-to-Verdict Binding (#2495)
Prevents aggregate pass-rate swaps, post-aggregation verdict swaps, mutated run observations, and missing plan artifacts from hiding regressions on explicitly protected evaluation cases while preserving plain aggregate sampling workflows and `#2415` timeout semantics:
- **Opt-in protected required cases (`src/decapod/plugins/eval.rs`)**: Repositories may explicitly freeze `required_cases` (case identity, fixture version, criterion version, input digest, planned repetition slots, and `independent_criterion` enforcement) and optional `policy_version` on `EvalPlan` without altering plain aggregate sampling plans. Retries (`--supersedes-run-id`) preserve historical attempts on their original slot without inflating planned coverage, and missing required cases cannot be masked by unrelated repeats. Any required-case regression, shared baseline+candidate failure, failed independent deterministic criterion (which a passing judge cannot override), incomparable metadata, or unresolved slot fails aggregation, `eval gate`, `validate_eval_gate_if_required`, and `verify_eval_gate_for_publish` while naming the exact case and evidence references deterministically regardless of ingestion order.
- **Immutable observation-to-verdict cryptographic binding & fail-closed live recheck (`src/decapod/plugins/eval.rs`)**: Every `EvalRun` computes an immutable `observation_digest` over its run identity, status, failure reason, timing/cost, `trace_hash`, deterministic criterion outcome, and frozen metadata, independent of mutable verdict pointers. Identical `ingest-run` redelivery is idempotent, whereas materially changed observations under the same logical slot archive prior state in `observation_history`, preserve `verdict_history` and prior traces, and detach active `verdict_ref` so prior passing verdicts cannot be inherited or replayed as `idempotent_replay: true`. `EvalAggregate` binds a canonical sorted per-run `evidence_manifest` digest so post-aggregation case swaps with identical pass counts fail live recheck, and missing plan or run/trace artifacts fail closed with `EVAL_EVIDENCE_UNAVAILABLE` unless a verified self-contained portable snapshot proves equivalent scope.

## Hardened Dependent Proof Invalidation, Offline Adopted-Decision Reverse Trace, and Semantic Inventory Qualification (#2492, #2494, #2277)
Closes three interrelated gaps across Decapod's proof adjudication, offline decision lineage, and release-bound semantic storage contract without adding a new database, graph engine, network requirement, or fifth invariant:
- **Withhold current proof credit for missing, conflicting, materially drifted, or defect-impacted dependency bindings (`#2492`)**: Ensures that at an unchanged candidate commit (`HEAD`), missing dependency coverage, conflicting un-superseded revisions (in any delivery order), material revision/digest drift, or an open blocking defect targeting a bound dependency (even from another `originating_obligation_id`) never falsely grants `still_applicable_proofs` or `CurrentProven`. Separates `MissingDependencyCoverage`, `ConflictingDependencyRevision`, `MaterialDependencyDrift`, and `OpenBlockingDefect`, enforces 100% permutation invariance with explicit authorized supersession precedence over input order, prevents `TrajectoryArtifact::canonicalized()` from silently discarding distinct same-ID `dependent_proofs` or `defect_dispositions`, and wires dependency invalidation into cold continuation (`reconstruct_cold_continuation_snapshot`) and supervisory re-entry (`observe.supervisory`).
- **Offline adopted-decision-version reverse trace without task IDs (`#2494`)**: Enables authorized cross-session repository decision adoption and supersession (`D1 -> D2`) while keeping local documents and external search results strictly advisory (`authority_class = "advisory"`, `creates_adoption = false`) and keeping upstream edits, title-only edits, duplicate feedback replays, and upstream visibility loss distinct from local revocation. Provides a strictly read-only, bounded reverse trace starting solely from `(decision_id, decision_version)` with zero task IDs supplied that identifies the exact bound checks and dependent obligations, separates evaluated software `(commit_sha, tree_sha)` from governance revisions, preserves historical `D1` passes, marks dependents `reassessment_required` rather than fabricating test failures, shows actual `D2` failure only once independently observed, enforces partial-page/truncated-scan/out-of-order replay guards (`can_conclude_no_dependents = false` on any incomplete search), and returns the smallest actionable discrepancy plus canonical `source_ref` directly in `recovery_plan.rs`, `supervisory.rs`, and `decapod observe supervisory --format json`.
- **Release-bound semantic inventory & reverse-traversal contract update (`#2277`)**: Reconciles `docs/datastore-v2/logical_contract_v1.json` against the live `v0.194.1` (`20085bec8`) 38-table SQLite catalog (including lazily initialized `causal_edges` and `external_observations`), annotates every relationship with traversal directionality (`reverse_traversable | directional_only | unsupported`), granularity, effective-time coordinates, and pagination/coverage disclosures, qualifies both `#2394` source-led reverse provenance and `#2494`'s 5-step adopted-decision chain (`external_source_version -> retrieval -> explicit_repository_adoption -> bound_check -> dependent_obligation`) with explicit `unsupported_hops`, preserves `cloud_support != "implemented_operational"`, and verifies renamed paths, duplicate blobs, same-name sources, citation-only tasks, and paginated omissions via executable conformance tests.

## Provider Handoff with Independent Enforcement Evidence and Complete Revocation Coverage (#2145, #2483)
Extends Decapod's local-first security and enterprise authentication contracts so second consumers can reproduce historical verdicts offline from durable state alone, denials never falsely imply enforcement, root-only (`R0`) key succession works without preloading successor keys, and enterprise revocation checks never mistake absent or regressed observations for valid authority:
- **Three-way post-denial reconciliation & boundary honesty (`#2145`, `src/decapod/core/action_admission.rs`)**: Holds a fixed `AdmissionVerdict::Deny` distinct across `ReconciliationStatus::DeniedWitnessedNonEffect` (independent witness of refusal and bounded non-effect), `ReconciliationStatus::DeniedUnobservedEvidence` (denial recorded without independent enforcement observation; denial alone never proves enforcement), and `ReconciliationStatus::DeniedEffectOccurredBreach` (witness or independent kernel readback shows the prohibited effect occurred despite denial). Attaches explicit `BoundaryObservabilityScope` (`decapod.boundary-observability.v1`, linking released `#2031`, `#2043`, `#2457` alongside the truthful unreleased status of `#2484` on `v0.194.1`/`origin/master`) and `ResidualTrustAssumptions` (`decapod.residual-trust-assumptions.v1`, identifying complete accepted-authority collusion and lost recovery-root `R0` limits without presenting quorums, signatures, or audit trails as capture guarantees or installing another universal operator root).
- **Root-only (`R0`) archival succession, 5-layer separation, conflicting issuers & freshness separation (`#2145`, `src/decapod/core/pq_archival_seal.rs`, `tests/action_admission_2031.rs`, `tests/wave6_pinnacle_roadmap.rs`)**: Bootstraps multi-link succession (`R0 -> R1 -> R2`) from `R0` alone via signed `AuthoritySuccessionCertificate` records under previously accepted amendment rules; separates all five verification layers (`seal_integrity`, `issuer_eligibility`, `scoped_delegation`, `policy_adjudication`, `observed_enforcement`); rejects authentic out-of-scope signers, scope broadening by delegates, self-authorizing amendments, unauthorized source names even for semantically equivalent rules, and `R1` attempts to rewrite `R0` history; preserves dissent, challenge, and forward-only authorized corrections with effective times; evaluates conflicting valid issuers order-independently (`[A, B] == [B, A]`) while keeping unrelated local work available; and keeps offline historical portability (`HistoricalPortabilityStatus::ReproducibleOffline`) strictly separate from current active enforceability (`CurrentEnforceabilityStatus`) across offline expiry and out-of-order stale reconnects.
- **Complete, fresh, non-regressed principal & delegator revocation coverage (`#2483`, `src/decapod/core/enterprise_auth.rs`, `tests/enterprise_auth_effective_config_2483.rs`)**: Fails closed when authoritative revocation feeds omit the session subject (`REVOCATION_SUBJECT_COVERAGE_MISSING`), omit the delegating human on delegated sessions (`REVOCATION_DELEGATOR_COVERAGE_MISSING`), or carry regressed epochs or stale `observed_at_epoch` timestamps (`REVOCATION_COVERAGE_STALE_OR_REGRESSED`), forbidding unscoped scalar fallbacks from silently masking missing per-subject entries when subject-scoped maps are present or required.

## Instance-Owned Path Preservation & External Configuration (#2601, #2602)
Enables template-derived repositories to declare instance-owned paths and external TOML configuration files in `.decapod/config.toml` so application upgrades refresh distributed files while preserving local data, local settings, modes, and absence verbatim—without granting external TOML files any governance authority or embedding application-specific path literals in the Decapod kernel.

## Cross-Principal Peer Collaboration Through Shared Governed State Without a Manager (#2681)
Qualifies decentralized multi-principal collaboration over Decapod's existing daemonless, repo-native governance kernel so independently authorized principals and heterogeneous agent sessions can coordinate complementary slices toward one accepted outcome without introducing a central scheduler, broker, global transcript, peer-to-peer authority service, or mandatory planner/manager seat:
- **Authenticated sender enforcement on shared-state writes (`src/decapod/lib.rs`, `src/decapod/core/todo.rs`, `src/decapod/plugins/federation.rs`, `src/decapod/core/obligation.rs`)**: Closes forged-sender and wrong-password silent auto-acquire gaps so explicit mismatched session credentials and spoofed `--agent`/`--actor` flags fail closed (`INVALID_SESSION` / `AGENT_IDENTITY_FORGED`), while `todo comment` and `obligation add` record the authenticated session actor.
- **Delegation withdrawal & revocation fencing (`src/decapod/core/effective_grant.rs`)**: Persists `task.delegation.revoke` events in the canonical `events` table (`events::TODO`) and monotonically fences target and descendant grants with `GrantRejectionReason::DelegationRevoked`.
- **Non-authoritative peer handoffs, concurrent gap reconciliation, composed verification, and cold-session durability (`src/decapod/core/peer_collaboration.rs`)**: Persists bounded `ScopedPeerRequest` proposals (`peer.request.propose` / `peer.request.withdraw`), concurrent `PeerGapProposal` reconciliations (`peer.gap.propose`), exact `(composed_head_sha, composed_tree_sha)` composed integration verdicts (`evaluate_composed_integration`), and epistemic impossibility/blocked records (`peer.obligation.impossibility_claim` / `peer.obligation.blocked`), ensuring proposals or knowledge notes never create custody, rewrite intent, widen scope, grant authority, or satisfy checks, green local checks alone never discharge broken or behavior-omitting composed integration, unsubstantiated impossibility claims downgrade to non-discharging hypotheses, and substantiated explicit `blocked` dispositions remain unresolved across cold session replacement.
