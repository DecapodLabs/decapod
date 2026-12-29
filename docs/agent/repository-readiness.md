## Repository-local readiness

Consumer repositories may select `proof.required_profile.id = "repo.pr-readiness.v1"`.
This supported profile proves the repository's reviewed local build/test commands,
not execution of GitHub Actions, Buildkite, release packaging, deployment, or an
unavailable platform matrix. Decapod's `decapod.pr-readiness.v1` profile retains its
complete finite source-CI contract. A candidate cannot replace an accepted Decapod
strict profile with repository-local proof. Unknown profile IDs still fail closed.

The repository profile requires `validation_buildkite_preflights = false`, a
nonempty set of unique `proof.commands` with `required = true`, and an explicit
`[proof.repository_contract]`:

- `reviewed_commands_digest`: review pin over commands, coverage and execution declarations
- `source_coverage`: one row for every discovered workflow; no duplicate,
  unknown, omitted, or excluded workflow mappings. A row either maps the
  workflow to real local proof (`{ source = "...", commands = ["..."] }`,
  nonempty list of configured required command names) or declares a reviewed
  CI-only limitation (`{ source = "...", ci_only = true, reason = "..." }`,
  `commands` omitted or empty). A `ci_only` row requires a nonempty `reason`,
  forbids mapped local commands (a `reason` without `ci_only`, or `ci_only`
  with commands, fails closed as a false coverage claim), is pinned by
  `reviewed_commands_digest`, and is reported in `validation-results.v3` as a
  `NonApplicable` limitation stage for that workflow — never counted as a
  passed or skipped check. When every discovered workflow is `ci_only`, the
  required local commands still execute normally as the repository's local
  build/test contract.
- `executions`: a table keyed by each required command name, containing either
  single-platform `program` (absolute canonical installed executable) and
  `toolchain_files` (nonempty map of labels to absolute canonical tool/runtime
  files), or a per-platform `platforms` table keyed by explicit canonical
  platform keys (`linux-x86_64`, `linux-aarch64`, `macos-x86_64`,
  `macos-aarch64`) where each platform entry provides its own `program` and
  nonempty `toolchain_files` (mutually exclusive with top-level `program` and
  `toolchain_files`), together with `environment` (explicit map), `directory`
  (repository-relative, default `.`), and `timeout_seconds` (1–7200). Every
  declared platform alternative is pinned by `reviewed_commands_digest` and
  preserved across accepted targets (`ACCEPTED_REPOSITORY_CONTRACT_CHANGED`); at
  execution time the host selects and byte-measures only the current host's
  reviewed platform entry, failing closed if that platform is missing or
  unsupported.

`proof.required_profile.reviewed_sources_digest` separately pins the full
workflow/action/helper/build inventory. `init` and `rpc --op agent.init` report
`inventory_digest` and `command_contract_digest` as read-only review aids. Inspect
all inputs and the intended coverage before explicitly entering either digest.
Neither initialization nor a matching digest executes proof or approves itself.
A changed workflow, command, arguments, requiredness, tool path, environment or
coverage mapping needs renewed review. Init reruns preserve both declarations.

Reconciling `source_coverage` and the reviewed digests is a repository-maintainer
review step on `.decapod/config.toml` (the live authority): edit the coverage
declaration, inspect the freshly reported `command_contract_digest` from
`rpc --op agent.init`, and enter the new reviewed digest yourself. There is no
agent-writable mutation operation that updates coverage or digests; `init` and
`agent.init` only report them as read-only review aids. This manual
reconciliation path is an explicit, separate limitation of the profile (#1531),
not a gap agents can close through any RPC op.

Review digests establish internal content consistency. Once the accepted target
has a repository-local contract, the candidate must preserve its required command
names, programs, arguments, measured-tool declarations, environment, directory,
timeouts and workflow coverage. Additional required checks are allowed. Replacing
or removing accepted checks, converting their coverage to CI-only, or changing
profiles returns `ACCEPTED_REPOSITORY_CONTRACT_CHANGED` before execution selection.
Editing and repinning candidate configuration cannot authorize that transition.
Replacement policy must first be independently accepted on the target or
authorized through a bounded, `policy.control`-gated transition approval in the
canonical main repository policy ledger. There is no agent-side waiver or
automatic policy migration. First adoption still requires explicit operator
review; a matching digest does not authenticate that reviewer.

`proof.commands[].command` names the declared executable (or uses its absolute
path); `args` remain separate literal arguments. Runtime resolves no YAML, shell
text, auto-installed tools, or ambient environment. The installed executable and
all declared toolchain files are byte-measured before and after execution. Their
transitive completeness and semantic coverage are repository-authored review
assertions, not facts inferred by Decapod. Use pinned installations and declare the
complete runtime closure. Prefer direct executable paths. On Unix, when a declared
PATH directory also contains unrelated executables, Decapod creates a temporary
directory of links to measured programs for each check. Only those names are
available through PATH. Declare every required helper explicitly. A conflicting
name, broken link or missing tool fails validation. Decapod skips a missing
PATH directory only when it is the declared program directory for another
platform and differs from the selected program directory. No manual tool directory or policy edit is needed for mixed installations.

Document ordinary workflow steps in repository contributor documentation.
An existing directive in `.decapod/OVERRIDE.md` changes the repository constitution
and remains subject to [owner authoring rules](state-model.md#4-constitution).
Resolving tool lookup grants no permission to change that directive.

The default HOME and temporary files use owned scratch, with no caller credentials
inherited. Direct shells, privilege/container
wrappers, recursive validators, daemon/network/external-write operations and
publication/deployment are unsupported. This adapter is not an OS sandbox.

Real Python, Node and Make executables may run reviewed repository code through
this local profile. Source is copied to a detached, immutable execution snapshot;
write generated output to the provided temporary scratch instead of the source
checkout. Any required command failure, timeout, output overflow, source mutation,
tool change, stale accepted target or incomplete evidence blocks readiness. Native
proof reports `scope = "repository_local_readiness"`; it makes no hosted-CI or
release assurance claim. A provider job that itself invokes `decapod validate`
still runs CI-local prerequisites, never recursively proves full publication.

For Nix projects, installing this profile is not evidence that daemon-backed
builds, remote builders or deployment ran. A supported local contract can use
preinstalled pinned formatters/test tools directly; unavailable build/deployment
proof remains a limitation to reconcile, not a successful or skipped check —
declare it honestly with a `ci_only` coverage row instead of mapping the
workflow to an unrelated local command.

Repository proof uses a sealed, argument-aware authorization path minted only
for the validated local contract and exact measured invocation. It does not add
Python, Make or other programs to the ordinary `proof_exec` default allowlist.
An authored `.decapod/EXTERNAL_ACTIONS.json` remains authoritative: an explicit
`proof_exec` or `repository_proof_exec` deny blocks the command, malformed policy
fails closed, and a present policy must explicitly allow proof execution. The
kernel never rewrites that policy to make a check pass.

## Supplemental Rust workers

A release containing `proof.rust_workers` supports required native Rust worker
verification after the full strict Decapod source profile passes. It does not
replace source CI, select the repository-local profile, install a controller or
authorize publication from a worker response. This source extension must first
be independently accepted and released before another feature uses it.

```toml
[proof.rust_workers]
reviewed_recipes_digest = "sha256:<reviewed recipe digest>"

[[proof.rust_workers.workers]]
name = "native-worker"
manifest = "assets/tools/native-worker/Cargo.toml"
features = []
metal_toolchain = true
timeout_seconds = 900
runs = [{ arguments = ["--probe"], proof_output = false }]
```

The manifest must be committed, declare a separate `[workspace]` and an explicit
`package.rust-version`, and have a committed sibling Cargo.lock. The controller
selects the installed Rust toolchain, runs locked release tests and each configured
run with literal arguments after Cargo's `--`, in an immutable source snapshot.
Shared recipes contain no installed tool paths. `agent.init` reports
`rust_worker_recipes_digest` as a read-only review aid; inspect the recipe before
explicitly updating its pin. Init preserves authored recipes. Accepted recipes
cannot be removed or changed by candidate policy; new recipes add required checks.

Workers have unique names. One manifest can have distinct feature-set variants
(for example CPU and CUDA); duplicate variants, including reordered features, fail.
Each variant uses its own target directory. Limits are four workers, eight runs per worker, sixteen unique feature names,
64 arguments/16 KiB per run, 4 KiB per argument and 1–1800 seconds per test/run.
The original validation deadline bounds the entire operation. Tool discovery does
not install Rust or copy an authenticated Cargo home. Optional Metal inventory on
macOS measures selected tools and macOS/iOS SDK metadata; it does not prove GPU
dispatch. This remains the existing reviewed-source execution model, without an
OS sandbox against malicious build scripts or attestation of every OS dependency.

`proof_output = true` appends a fresh private `--proof-output` destination. The
worker must write a nonempty JSON object of at most 1 MiB using private regular
file permissions and a single link. Missing, unsafe or malformed diagnostics
fail the phase. Private command output, timing, termination, failure observations
and diagnostic hashes remain under the validation evidence directory. Their
`publication_ready=false` scope cannot replace the outer complete validation
result. Source, policy, tools and a fresh accepted target are rechecked after the
phase. Numeric/model claims still need independent reference and calibration
evaluation evidence; command success alone establishes neither.

## Optional CI-attested validation policy

`proof.ci_attested` selects provider-attested validation instead of execution
archive collection. It is absent by default. Its schema is
`decapod.ci-attested-validation.v1`. The exact policy and Buildkite enablement
must already be accepted on the target: a candidate cannot enable or change its
own acceptance policy. Each workflow lists all required native step keys,
explicit auxiliary step keys, and mappings from the independently compiled
required check catalog to native steps. Missing, unknown, duplicate, retried,
skipped, soft-failed or unsuccessful jobs fail closed.

The adapter verifies provider-owned HTTPS metadata for the configured repository,
pipeline, workflow, branch and exact commit. All declared jobs must terminate
successfully. The resulting observation binds source, accepted base, intent,
configuration, required checks and original metadata digests. This explicitly
trusts the configured CI executor to implement the declared checks. It does not
claim measured remote binary, toolchain, log or output hashes. A successful
CI-local validation job alone does not satisfy the complete required profile.

This optional controller capability requires a separately reviewed, accepted job
mapping before activation. Its historical rollout exception does not authorize
later changes. New prerequisites and features must pass normal full validation
using an independently supported released controller before publication.

Validation establishes whether the agent's work has converged on the user's
declared intent and satisfies the conditions for integration. Its assurance is
bounded by the declared requirements and checks. A subsequent readiness decision
evaluates that result; the project principal controls standing delegation and
the agent publishes through the applicable gate. By default
(`[governance].main_merge = false` without standing PR merge delegation), the
human retains merge authority. When accepted base policy explicitly delegates
direct merge (`[governance].main_merge = true`) or standing PR auto-merge
authority and exact candidate/target validation passes cleanly, the agent
advances autonomously to the authorized terminal delivery endpoint without
asking redundant follow-up confirmation, while candidate edits can never expand
merge authority beyond accepted policy. Required reviews, checks, and merge
queues still apply to the repository's delivery path. This principle adds no
unimplemented guarantee.

## Optional Laya post-validation assessment

```toml
[laya]
mode = "disabled" # default; no model/runtime needed
```

Explicit opt-in uses `mode = "required"` and the reviewed `model_manifest_digest`
printed by `decapod setup laya`. Init can select that reviewed digest without
installing or executing a model. Omitted options preserve current Laya policy,
backend preference, CPU fallback and local binding settings. Dry-run is read-only.

### Diagnostic gate overrides and full readiness

`DECAPOD_VALIDATE_SKIP_GIT_GATES` and
`DECAPOD_VALIDATE_SKIP_TOOLING_GATES` are presence-based diagnostic flags.
`DECAPOD_VALIDATE_SKIP_FINGERPRINT_GATES` uses its existing truth-value parser.
An active override produces `READINESS_GATE_OVERRIDE_UNSUPPORTED` for full
validation, supported workspace publication and validated completion, including
historical completion admission. Remove it and collect fresh applicable proof;
reusing a cached receipt does not grant the missing authority.

CI-local and project-prerequisite diagnostics keep explicit partial scope and
cannot authorize publication. Historical observations remain inspectable. Broker
requests preserve their caller diagnostic scope, and local validated completion
rejects before broker handoff. An unknown write outcome still requires inspection;
never replay it merely because an override was removed. Direct unrestricted Git
and filesystem access remain outside this local operation boundary.

### Machine-Adjudicated Repository Contract Transitions (#1738, #2294, #1949)

**Foundational Authority Model:** Session establishes operational authority. Intent establishes purpose. Custody establishes ownership of execution. Trajectory establishes continuity. Proof establishes admissibility. Kernel enforces invariants. Zero mandatory human authorization ceremonies (no WebAuthn, Touch ID, passkeys, approval links, hand-signed receipts, manual CLI ceremonies, or Decapod-imposed maintainer PR-review ceremonies) exist in the governed engineering lifecycle.

For an already accepted `repo.pr-readiness.v1` contract, Decapod adjudicates every transition **deterministically and non-circularly in two layers**:

1. **Layer A — Deterministic Monotonic Non-Weakening Adjudication:**
   - **Strict candidate self-consistency:** `reviewed_sources_digest` MUST match the current Git tree source inventory (`PROOF_PROFILE_RECONCILIATION_REQUIRED` if stale), `reviewed_commands_digest` MUST match `command_contract_digest` (`STALE_COMMAND_CONTRACT` if stale), and `validate_contract` MUST pass completely.
   - **Immutable authority boundaries (ALWAYS fail-closed, NO human override):**
     - Downgrading `decapod.pr-readiness.v1` to `repo.pr-readiness.v1` (`REQUIRED_PROFILE_DOWNGRADE`) or replacing `repo.pr-readiness.v1` with another profile is rejected.
     - Mutating `canonical_local_target` or mutating/widening `non_verification_paths` is rejected.
     - Weakening `targets` (removing an accepted target, command, `depends_on`, `shared_inputs`, or compatible platform) is rejected; additive targets, commands, dependencies, shared inputs, and platforms are allowed.
   - **Command & execution monotonicity:** Every accepted command MUST remain present with `required = true`, identical `command`, `args`, `directory`, `environment`, `timeout_seconds >= accepted`, and identical `program` and `toolchain_files` for every accepted platform (or single-platform declaration). Adding new `required = true` commands or new canonical platform keys is strictly additive and allowed. Legacy bases without `proof.repository_contract` (`accepted_contract == None`) bootstrap autonomously once `preserve_legacy_accepted_commands` and `validate_contract` pass.
   - **Source coverage monotonicity:** For every accepted `source_coverage` row whose workflow still exists in the candidate tree:
     - Locally mapped workflows (`ci_only = false`) MUST remain `ci_only = false` and retain every accepted command (supersets allowed); downgrading `!ci_only` to `ci_only = true` fails closed.
     - `ci_only = true` workflows may remain `ci_only = true` (with a nonempty reason) or upgrade to `ci_only = false` with required local commands.
     - Newly discovered workflows may be mapped to required local commands or declared `ci_only = true` with a nonempty reason (reported as an explicit limitation, never counted as passed).
   - Weakening any accepted obligation fails closed with `ACCEPTED_REPOSITORY_CONTRACT_CHANGED`. Because `autonomous_remediation_permitted = true` and `human_authorization_required = false`, the agent repairs the contract or reconciles stale digests autonomously and reruns `decapod validate`. Non-weakening reconciliation of `.decapod/config.toml` is kernel-admissible through `decapod action write` (#2594). Declaration order of `[proof].commands` is free, but names must be unique. Non-monotonic verifier replacement requires an independently verified decision bound to the exact transition and otherwise fails with a single `POLICY_TRANSITION_DECISION_REQUIRED` request.

2. **Layer B — Non-Circular Dual-Root Local Verification:**
   - Decapod computes the **accepted command verifier closure** starting strictly from files directly named in `accepted_commands` (`command`, `args`, `executions[*].environment`, plus invoked `package.json` `scripts` entries) and non-`ci_only` workflows in `accepted.source_coverage`, tracing direct static imports/sources only within `scripts/` and `assets/{scripts,tools,build}/` (never `package.json`, never `ci_only = true` workflows, never unreferenced scripts).
   - **Mode 1 (`BaseVerifierIntact`):** When every path in the accepted command verifier closure (and every invoked `package.json` script entry) is byte-for-byte identical between `accepted_base_sha` and `candidate_head_sha`, Decapod executes the non-weakened candidate contract directly against the frozen candidate snapshot with zero extra overhead.
   - **Mode 2 (`DualRootRequired`):** When one or more verifier entrypoints, static verifier helpers, or invoked `package.json` script entries changed, Decapod executes **two sealed frozen-snapshot passes**:
     1. **Pass 1 (Accepted-Base Verifier Overlay):** Materializes a frozen snapshot of `candidate_head_sha`, overlays exact `accepted_base_sha` blob bytes and modes for every changed verifier path (and accepted-base `package.json` `scripts` when an invoked script changed), and runs every accepted proof command. Failure rejects fail-closed with `ACCEPTED_BASE_VERIFIER_FAILED` — preventing circular self-validation by weakening a verifier script against broken code.
     2. **Pass 2 (Pure Candidate Contract):** Executes every candidate command against a fresh, un-overlaid frozen candidate snapshot. Both Pass 1 and Pass 2 MUST pass.

3. **Auditable Owner-Authorized Layer B Contract Transitions (`decapod.contract-transition.v1`, `#2818`):**
   - By default, every unapproved test or verifier edit continues to fail closed with `ACCEPTED_BASE_VERIFIER_FAILED` (`OverrideEligibility::NonOverridable`).
   - When a repository owner explicitly authorizes an intentional breaking UI/API contract change that retires an old accepted-base test assertion, they may declare a bounded `[[proof.contract_transitions]]` entry in `.decapod/config.toml` (`schema = "decapod.contract-transition.v1"`):
     - `accepted_base_sha`: exact lowercase hex Git commit OID (40 or 64 chars) binding the transition to the accepted base
     - `retired_verifier_path`: exact repo-relative path of the retired test/verifier file
     - `retired_verifier_sha256`: exact 64-char lowercase hex SHA-256 of `retired_verifier_path` at `accepted_base_sha`
     - `replacement_verifier_path`: exact repo-relative path that MUST exist as a non-empty regular file in the candidate tree and remain covered by Pass 2
     - `owner_decision_ref`: non-empty auditable reference (issue/PR/ADR URL)
     - `reason`: non-empty justification for retiring the accepted assertion
     - `owner_public_key_hex` + `signature_hex` (optional pair): 64-char lowercase hex Ed25519 public key and 128-char lowercase hex signature over the canonical JSON tuple payload `(schema, accepted_base_sha, retired_verifier_path, retired_verifier_sha256, replacement_verifier_path, owner_decision_ref, reason, owner_public_key_hex)`
   - **Fail-closed trust anchor (candidate branches can NEVER self-authorize):**
     - **Accepted-base-declared:** An unsigned `[[proof.contract_transitions]]` record is admitted ONLY when the identical record already exists on `accepted_base_sha:.decapod/config.toml` and binds either `accepted_base_sha` directly or its immediate first parent when freshly introduced on `accepted_base_sha` (auto-expiring as soon as the accepted base advances).
     - **Owner-Ed25519-signed:** A candidate-branch `[[proof.contract_transitions]]` record is admitted ONLY when `accepted_base_sha` matches the actual accepted base commit exactly, `owner_public_key_hex` is already pinned on `accepted_base_sha` (via `[proof].contract_transition_owner_keys` in accepted-base `.decapod/config.toml` or accepted-base `.decapod/repository-policy-signers.json`), and the Ed25519 signature verifies cleanly. Candidate-introduced keys are never trusted.
   - Only verified `retired_verifier_path` entries are excluded from Pass 1 overlay; every unaffected sibling verifier path continues to be overlaid and enforced in Pass 1, and full Pass 2 executes all candidate tests including `replacement_verifier_path`. Every applied transition is recorded in `applied_contract_transitions` across `ValidationReport`, `dual-root-base-*.diagnostic.json`, `applied-contract-transitions.json`, and `native-readiness-receipt.json`.

Run CI with an independently configured checkout of the candidate commit and the protected target available as a remote-tracking ref under `origin`. Independent accepted reference authority (`#2043`), exact-scope session custody, `#1776` kernel security invariants, and externally imposed OS/infrastructure/resource-access boundaries remain fail-closed. The `ci_local` result remains bounded to CI-local verification.

## Offline canonical local Git targets

For a solo local repository, an operator may explicitly accept
`proof.repository_contract.canonical_local_target = true` together with
`repo.backend = "local"`, an explicit `repo.base_branch`, the existing
`repo.pr-readiness.v1` profile and `validation_buildkite_preflights = false`.
Review the complete commands, execution closure and source coverage first;
`agent.init` reports the new command-contract digest without accepting it.
The target choice is part of that digest. Commit this reviewed contract on the
canonical repository's accepted branch **before** creating the worker. A
candidate-only flag, repinned digest or changed branch cannot authorize it.
Absence/false retains the existing GitHub target transport and prior digests.

Create/claim the task and use `workspace ensure` normally. From its clean,
checkpointed, committed candidate, the runtime contract is the ordinary command:

```console
decapod validate --format json
decapod qa verify commit <exact-candidate-sha>
```

The first command runs the real declared checks through the existing sealed
snapshot runner; the second independently inspects durable canonical history.
No hosted CI invocation, forge API, model prompt instruction, transport override
or replacement verifier is needed for this target. The JSON readiness result
uses `scope=repository_local_git_readiness`, with `ready=true` only when the
required local proof passes, and outer `publication_ready=false`. The separate
`workspace publish` boundary rejects this authority before remote mutation.
Local readiness does not authenticate a forge target or grant a merge right.

The identity is bound to the canonical local repository location and Git metadata,
not a user-authored repository label. The kernel reads that repository's exact
`refs/heads/<accepted-branch>` with installed Git and disabled ambient redirects,
replacement objects, transport and hooks. It checks authority and target before
and after proof, alongside the existing candidate, computed integration,
requirements, tools and custody bindings. Changing source, accepted target,
authority or required policy makes old proof inapplicable; historical success is
preserved. Refresh the workspace's accepted base through governed synchronization
and revalidate the resulting candidate. A fake success report cannot supply
missing current canonical proof.

This first adapter supports a canonical non-bare local checkout and its governed
Git worktrees/local-clone workspaces. Arbitrary bare upstreams, portable identities
across moved repositories, isolated execution and authenticated cloud/forge
acceptance remain unsupported. Local policy, verifier, task state and source
share the OS user's trust domain: protect the canonical checkout and toolchain;
hashes/session files are not an independent security boundary. Cloud selection
never falls back to local proof. An accepted strict source-PR or external proof
requirement remains required. A reviewed `ci_only` limitation is not execution
of the external job or equivalent assurance.

`tests/entrypoint_correctness.rs::canonical_local_target_cli_readiness_is_source_bound`
reproduces operator-reviewed acceptance, task claim, governed workspace, actual
CLI proof, history inspection, unchanged revalidation, and stale/forged-source,
target-movement, revocation and publication refusals. It uses the actual binary
without a replacement `Host` or fake command output. Required GitHub execution
supplies regression evidence; the fixture's own acceptance path invokes no
hosted provider. Test workers are deterministic, not LLM integration proof.
The test emits bounded timing and retained-evidence-size observations. No new
journal/table or duplicate source snapshot store is introduced; existing evidence
retention and validation history apply. Full ten-worker A–H proof and independent
remote publication remain separate unresolved requirements.

## Target-scoped repository proof (#1740)

Repositories using `repo.pr-readiness.v1` may declare an optional reviewed map
`[proof.repository_contract.targets.<name>]` (`DeploymentTargetContract`) with:

- `commands`: non-empty list of configured required command names for that target slice
- `depends_on`: optional upstream target names included transitively
- `shared_inputs`: optional repository-relative prefixes or globs (`*`, `**`) whose
  intersection with `<accepted_base>..HEAD` changed paths expands proof to include
  that target and its dependencies
- `platforms`: optional canonical host platform keys (`linux-aarch64`, `linux-x86_64`,
  `macos-aarch64`, `macos-x86_64`) compatible with that target's executor

`command_contract_digest` preserves pre-#1740 digests byte-for-byte when `targets` is
empty and binds `targets` when non-empty. Adding, removing, or editing a target
requires a policy transition approval bound to the exact candidate, accepted
base, and reviewed command and source digests. Unapproved changes fail with
`ACCEPTED_REPOSITORY_CONTRACT_CHANGED`.

Passing `--target <name>` to `decapod validate` (or `target` on RPC `validate.run`)
resolves the selected target's `depends_on` closure plus any targets matched by
changed `shared_inputs`, and runs only those obligations on compatible executors.
Unrelated targets and unavailable foreign-host executables are excluded without
weakening full validation (`decapod validate` without `--target`). Target-scoped
results carry `scope = "repository_target_readiness"` (or
`"repository_local_git_target_readiness"`), bind the target closure and exact
candidate SHA into `native-readiness-receipt.json` and `CompletedReadinessEvidence`,
keep `publication_ready = false`, and are rejected by full-repository PR publication,
workunit `VERIFIED` promotion, and unrelated target lookups.
When the canonical journal holds only target-scoped proof for the candidate,
failed full publication or verification reports `TARGET_SCOPED_PROOF_REJECTED`
and directs the caller to run unscoped `decapod validate`.
