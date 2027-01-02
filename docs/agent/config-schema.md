# Configuration Schema (Auto-generated)

```rust
pub struct DecapodProjectConfig {
    #[serde(
        default = "default_config_schema_version",
        deserialize_with = "deserialize_config_schema_version"
    )]
    pub schema_version: String,
    #[serde(default)]
    pub init: InitConfigSection,
    pub repo: RepoContext,
    #[serde(default)]
    pub governance: GovernanceConfig,
    #[serde(default)]
    pub proof: crate::core::proof::ProjectProofConfig,
    #[serde(default)]
    pub custody: CustodyConfig,
    #[serde(default)]
    pub tracker: TrackerConfig,
    #[serde(default)]
    pub context: DeclaredContextConfig,
    #[serde(default, skip_serializing_if = "WorkspaceConfigSection::is_default")]
    pub workspace: WorkspaceConfigSection,
    /// Optional top-level shorthand for `[governance.db_maintenance]` (#1568).
    #[serde(
        default,
        skip_serializing_if = "crate::core::db_maintenance::DbMaintenanceConfig::is_default"
    )]
    pub maintenance: crate::core::db_maintenance::DbMaintenanceConfig,
    /// Optional top-level `[agent_maintenance]` shorthand for `[governance.db_maintenance]` (#1568).
    #[serde(
        default,
        skip_serializing_if = "crate::core::db_maintenance::DbMaintenanceConfig::is_default"
    )]
    pub agent_maintenance: crate::core::db_maintenance::DbMaintenanceConfig,
    #[serde(
        default,
        skip_serializing_if = "crate::core::laya_readiness::Configuration::is_default"
    )]
    pub laya: crate::core::laya_readiness::Configuration,
    /// Repository-accepted security enforcement profile and mediation policy (#2031, #2032, #2145).
    #[serde(default, skip_serializing_if = "SecurityConfig::is_default")]
    pub security: SecurityConfig,
    /// Opt-in repo-local supply-chain SBOM, provenance, and runtime-digest policy gates (#2451).
    #[serde(
        default,
        skip_serializing_if = "crate::core::supply_chain::SupplyChainPolicyConfig::is_default"
    )]
    pub supply_chain: crate::core::supply_chain::SupplyChainPolicyConfig,
    /// Opt-in repo-local tri-mode delivery policy (`decapod.delivery.policy.v1`, #2457).
    #[serde(
        default,
        skip_serializing_if = "crate::core::delivery_execution::DeliveryPolicyV1::is_default"
    )]
    pub delivery: crate::core::delivery_execution::DeliveryPolicyV1,
    /// Instance-owned path preservation policy across governed template upgrades (#2601).
    #[serde(
        default,
        skip_serializing_if = "crate::core::instance_upgrade::InstanceUpgradePolicyConfig::is_default"
    )]
    pub upgrade: crate::core::instance_upgrade::InstanceUpgradePolicyConfig,
    /// Declared instance-owned external TOML configuration files without governance authority (#2602).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_configs: Vec<crate::core::external_config::ExternalConfigDeclaration>,
    /// Optional default agent harness and model routing preferences (#2567).
    #[serde(default, skip_serializing_if = "AgentConfig::is_default")]
    pub agent: AgentConfig,
    /// Optional operational state repository topology (`<repo>.decapod` sidecar, legacy `sqlite`, or `cloud`, #2652/#2660).
    #[serde(
        default,
        skip_serializing_if = "crate::core::state_backend::StateRepoConfig::is_default"
    )]
    pub state: crate::core::state_backend::StateRepoConfig,
    /// Opt-in bounded optional capability discovery preferences (#2769).
    #[serde(
        default,
        skip_serializing_if = "crate::core::optional_capabilities::OptionalDiscoveryConfig::is_default"
    )]
    pub capabilities: crate::core::optional_capabilities::OptionalDiscoveryConfig,
    /// Optional per-repository machine registration and offline lease preferences (#2775).
    #[serde(
        default,
        skip_serializing_if = "crate::core::machine_lease::MachinesConfig::is_default"
    )]
    pub machines: crate::core::machine_lease::MachinesConfig,
    /// Optional versioned Constitution content provider pin (`decapod.plugin.rpc.v1`, #2767).
    #[serde(
        default,
        skip_serializing_if = "crate::core::constitution_provider::ConstitutionProviderConfig::is_default"
    )]
    pub constitution: crate::core::constitution_provider::ConstitutionProviderConfig,
    /// Optional declarative project plugin pins, enablement, and explicit provider overrides (#2816).
    /// NEVER stores tokens, credentials, or secrets.
    #[serde(default, skip_serializing_if = "ProjectPluginsConfig::is_default")]
    pub plugins: ProjectPluginsConfig,
    /// Optional top-level shorthand for `[proof].skip_validation`.
    /// Defaults to false (fail-closed): Decapod-managed repos refuse to submit
    /// GitHub PRs until local validation passes green. Setting `skip_validation = true`
    /// in the accepted base `.decapod/config.toml` explicitly opts in to allowing
    /// unvalidated/broken PR submissions; candidate branches cannot self-authorize it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub skip_validation: bool,
}
```

## Minimum disk space and capacity budgets for managed workspaces (#2035)

For each new managed worktree or container clone, Decapod reads the selected
committed base's `workspace.min_free_bytes`. When omitted, the default floor is
5% of the destination volume's total capacity, rounded down to bytes and
clamped between 512 MiB and 32 GiB. A 100 GiB volume therefore requires 5 GiB
free. An explicit positive value sets the floor in bytes. An explicit zero
disables this floor. Other configured budgets still apply.

Use `decapod workspace storage --json` for the local default base's
`disk_floor` observation (base_commit, min_free_bytes, available_bytes and
source, either committed or default). Null means unknown. This read does
not fetch or allocate. A different base or a later fetch can change the floor.

Admission refuses allocation below the floor or when it cannot measure the
required space. Reuse of a registered worktree does not allocate another
checkout. This point-in-time check does not reserve filesystem space.

Additional optional committed-base `[workspace]` keys govern #2034/#2035 storage
budgets and N-agent admission:
- `workspace.soft_free_bytes`: soft free-space threshold that triggers bounded automatic GC before admission.
- `workspace.repo_budget_bytes`: physical byte budget across the repository and managed workspaces.
- `workspace.workstream_budget_bytes`: physical byte budget per workstream.
- `workspace.max_concurrent_workspaces`: concurrent active workspace cap.
- `workspace.isolation_mode`: `auto | linked_worktree | standalone_clone | reflink_clone | trusted_alternates | sparse_worktree`.
- `workspace.gc_debounce_seconds`: minimum interval between opportunistic bounded GC passes (bypassed under capacity pressure).
- `workspace.override_authority`: explicit authority label required to override soft/budget capacity denials.

When pressure exceeds a configured budget or floor, admission runs bounded #2034
GC once before denying with `WORKSPACE_CAPACITY_EXCEEDED` or
`WORKSPACE_DISK_SPACE_LOW` diagnostics carrying `reclaimable_bytes`, `live_bytes`,
and `uncertain_bytes`.

## Invalid configuration and repair (#1771)

A repository can commit a minimal `[repo]` section with `backend = "darkmatter"`.
The legacy value `"cloud"` selects the same hosted backend. Upgrade all clients before switching an existing checkout to `"darkmatter"`.
Omitted `schema_version` and `[init]` use the current defaults. An explicit
`schema_version` must be `"1.0.0"`. Invalid TOML, known field types/enums,
unsupported versions and unknown fields in protected sections reject ordinary
mutation with `INVALID_CONFIG_SCHEMA`. The diagnostic identifies the offending
input and points to `decapod docs show config-schema --source embedded`.
Read-only `data schema` and RPC `schema.get` remain usable before config,
sessions, migrations or workspace preparation. Correct the candidate config
and retry the ordinary operation; schema validity does not grant authority.
Unknown extension sections retain their existing compatibility; this is not
a universal unknown-key prohibition.

## RBAC exceptions and Laya

`[governance.rbac]` declares `actor_roles`, `journal_repair_roles`,
`legacy_todo_reconcile_roles` and `validation_bypass_roles`, all empty/denied by
default. The main
repository's existing branch-safe resolver supplies the bounded policy read.
An unaccepted main-root feature checkout cannot grant exceptions, shared
claims or remove Git-backed approval requirements. Its base selector cannot
declare that same feature ref protected. Protected main/mainline policy and
independently selected accepted refs remain cooperative host-local authority;
Git administrator access and mounted host policy require their external host
boundary. Journal
repair requires an explicitly granted role and records the policy fingerprint
with the reviewed repairs. `validate --bypass-validation --bypass-reason`
requires its own role and leaves proof and publication readiness false.
These actor labels are cooperative identities, not authenticated users.

`[governance.db_maintenance]` is default-deny (`enabled = false`). When the
canonical main-repository `.decapod/config.toml` sets `enabled = true` on a
`local` backend, authenticated agents inside their claimed `.decapod/workspaces/*`
worktree may invoke the allowlisted safe capability slice (`db.inspect`,
`db.verify`, `db.lock.diagnose`, `db.lock.retry`, `db.lock.release_own`,
`db.backup` under `.decapod/backups/`). Worktree or unmerged-branch config edits
cannot self-elevate, `db.recover` remains reserved for repository `owner` repair
authority (`#1590`), `backend = "darkmatter"` fails closed (`CLOUD_PRINCIPAL_UNVERIFIED`)
until Darkmatter verifies a repository-privileged human principal, raw SQL /
`sqlite3` / vacuum / restore remain unmodeled, and every attempt writes a
redacted NDJSON audit entry (`implies_validation_ready = false`).

`[laya] mode = "disabled"` is the default. Set `mode = "required"`
and install the reviewed profile to opt in to post-proof Laya judgment.
Required accepted policy cannot be silently disabled.

## Direct main-merge policy (#1468)

`[governance].main_merge` defaults to `false` (fail-closed) and is omitted when
false. A human maintainer may explicitly opt in to direct merge to main after
full validation passes by setting `main_merge = true` in the accepted base
repository's `.decapod/config.toml`. A candidate workbranch cannot self-authorize
`main_merge = true` beyond accepted policy (`POLICY_SELF_AUTHORIZATION_REJECTED`),
and direct merge always fails closed if the target base moves after validation.

## Pull request review

An agent may merge a PR in an accepted PR workflow after exact candidate and
target validation passes and the forge confirms every required check and
approval. Set `require_human_pr_review = true` under `[governance]` on the
accepted base to require a human review before merge. The default is `false`.
This requirement takes precedence over `standing_pr_merge` and `main_merge`.
A candidate cannot remove it to authorize itself. The legacy
`standing_pr_merge` setting still declares a PR workflow and retains its
separate effect on autonomous hook permissions.

For `govern plan advance-delivery`, pass `--pr-reviews-satisfied` when the
forge confirms all applicable reviews are satisfied, including a confirmed
empty set of required reviews. Unknown or pending requirements block merge.
## Local validation before GitHub PR submission (`skip_validation`)

By default (`skip_validation = false`), Decapod-managed repositories refuse to
submit GitHub PRs via `decapod workspace publish` (and `decapod setup hook --pre-push`)
until local validation passes green (`LOCAL_VALIDATION_REQUIRED_BEFORE_PR`), even
when remote CI preflights (`validation_github_actions_preflights` or
`validation_buildkite_preflights`) are also configured.

Projects that explicitly want to allow unvalidated or broken PR submissions may
opt in by committing `skip_validation = true` (at the top level, under `[proof]`,
or under `[governance]`) in the accepted base branch's `.decapod/config.toml`.
Candidate branches cannot self-authorize `skip_validation = true` beyond the
accepted base policy (`POLICY_SELF_AUTHORIZATION_REJECTED`). When active,
`workspace publish` emits an explicit warning and never fabricates a passing
validation proof.

## Cooperative shared-claim policy

`[governance].allow_basic_shared_claims` defaults to `false`. A project may set
it to `true` in the main repository's `.decapod/config.toml` to allow a
basic-trust agent to join an existing task with a different primary owner as a
secondary owner. This setting affects the local backend's `todo.claim.shared`
verified-trust threshold only. It does not raise the stored trust level, allow
untrusted agents, create a primary claim, weaken a stronger trust requirement,
or bypass approval, dependency or other gates. Cloud-backed claims do not use
this policy. The false default is omitted when Decapod serializes config;
older versions may reject a config that explicitly contains the new field.

This is a cooperative local policy, not authentication. An independently
accepted main policy can enable the switch, and agent labels can be impersonated. The
config fingerprint in an audit record shows the bytes used, not who edited them
or who invoked the claim. The main repository config is read rather than the
candidate workspace config; if the main root cannot be resolved or the config
is malformed, oversized, a symlink or not a regular file, the opt-in fails
closed. This feature does not defend against hostile processes with the same
filesystem or datastore access.

A successful use records the asserted agent and primary owner labels, task and
config SHA-256 in a `policy.basic_shared_claim.used` event in the ownership
transaction. Each operation snapshots config before acquiring the write lock;
a change after that snapshot may not stop an in-flight claim. Turning the flag
off prevents later uses but does not remove existing secondary owners. This is
not an audited grant of verified trust or proof of human approval.


## Repository Backends: Decapod Local (`<repo>.decapod` Memoria Sidecar), Darkmatter, and Legacy SQLite

### Canonical Configuration Matrix (`#2725`, `#2722`, `#2534`, `#2652`)

This matrix is the single authoritative contract superseding earlier stage-specific notes in `#1110` and `#2652`, while preserving `#2534` / `DecapodLabs/dactyl#207` hosted spelling compatibility:

| `[repo].backend` (input) | Emitted `[repo].backend` | Emitted `[state].backend` | Existing pre-migration `.decapod/data/decapod.db`? | Active Runtime Storage | Silent upload / authority change? |
| --- | --- | --- | --- | --- | --- |
| *(omitted)* or `"local"` | `"local"` | `"sidecar"` (on fresh `init`) | **No** (or migrated) | **Memoria sidecar** (`<parent>/<repo>.decapod` + Plane 4 host-local `witnesses.db`); zero `decapod.db` created | None |
| *(omitted)* or `"local"` | `"local"` | *(omitted)* | **Yes** (no persisted migration receipt in `<repo>.decapod/.local/witnesses.db`, no `<repo>.decapod`, no `[state].backend = "sidecar"`) | **Legacy SQLite compatibility mode** (`.decapod/data/decapod.db`) until explicit `decapod state migrate` | None |
| `"state"` or `"sidecar"` *(compatible aliases)* | `"local"` | `"sidecar"` | Any (explicit sidecar selection) | **Memoria sidecar** (`<parent>/<repo>.decapod` + Plane 4 `witnesses.db`) | None |
| `"sqlite"` | `"sqlite"` | `"sqlite"` | Explicit legacy opt-in / verified rollback | **Legacy SQLite** (`.decapod/data/decapod.db`); refused as a candidate downgrade from accepted sidecar (`BACKEND_POLICY_DOWNGRADE`) | None |
| `"darkmatter"` or `"cloud"` *(compatible alias)* | `"darkmatter"` | *(cloud)* | Never opened or created | **Darkmatter hosted** via Dactyl (`decapod cloud login\|status\|projects\|project`); zero local SQLite fallback | None |
| Any unknown value | *(rejected)* | *(rejected)* | N/A | **Fail-closed:** CLI exits code `2`; config parse fails with `INVALID_CONFIG_SCHEMA` | None |

- **Decapod Local (`repo.backend = "local"`, default; compatible aliases `"state"`, `"sidecar"`):** Free, offline Git-native sibling state, knowledge, and orchestration repository (`<parent>/<repo>.decapod` ↔ `<org>/<repo>.decapod`) powered by `memoria-core` plus host-local Plane 4 `witnesses.db`, creating zero `.decapod/data/decapod.db` files on fresh installs or migrated repos (`decapod init`, `decapod state {explain|status|init|migrate|verify|rollback}`). Existing unmigrated repositories carrying a pre-migration `.decapod/data/decapod.db` remain safely readable in legacy SQLite compatibility mode until explicit `decapod state migrate`.
- **Single-writer cutover & cold-interruption safety (`decapod state migrate` / `verify` / `rollback`):** `decapod state migrate` acquires an exclusive OS lock (`$TMPDIR/decapod-locks/state-migrate-<repo-hash>.lock`), writes a SHA-256-verified frozen pre-v1 backup (`.decapod/data/decapod.db.pre-v1-backup`) and a crash-resumable migration checkpoint in `<parent>/<repo>.decapod/.local/witnesses.db` (`host_kv_meta`, namespace `state_migration`), fences concurrent SQLite and Sidecar mutations fail-closed with `MIGRATION_IN_PROGRESS` so two active writers can never split-brain, re-verifies `decapod.db` SHA-256 and read-back parity before atomically switching `.decapod/config.toml` to `[repo].backend = "local"` + `[state].backend = "sidecar"` and retiring active `decapod.db`, persists the verified migration receipt in `.local/witnesses.db` (`host_kv_meta`), and clears the checkpoint entry only after cutover completes (legacy `.decapod/data/migration_checkpoint.json` / `migration_receipt.json` files are read only for backward compatibility and are never newly written). Interrupted migrations resume cleanly on restart (`decapod state migrate`) or abort non-destructively (`decapod state rollback`).
- **Darkmatter (`repo.backend = "darkmatter"`, alias `"cloud"`):** Optional Pro hosted repository-bound backend via Dactyl (`decapod init --backend darkmatter`, `decapod init --proof --backend cloud`, `decapod cloud login|status|projects|project`). Preserves canonical emitted `"darkmatter"` spelling while accepting both `"darkmatter"` and `"cloud"` on input. Routes `todo` and `knowledge` operations natively over unified Memoria Cloud (`/functions/v1/decapod-onboarding/cloud-control` `memoria_write`/`memoria_read`), honoring loopback `DECAPOD_CLOUD_TEST_ORIGIN` when `DECAPOD_TEST_MODE=1`, emitting `"backend": "darkmatter"` in JSON envelopes, and failing closed without ever falling back to local Git `"state"` sidecar or local SQLite and without silently uploading local state.
- **Legacy SQLite (`repo.backend = "sqlite"`):** Explicit opt-in local SQLite datastore (`.decapod/data/decapod.db`) for pre-migration compatibility and verified `decapod state rollback` (`decapod init --backend sqlite`).
- **Explicit cloud adapter environment:** Explicit adapter/test callers configure `DECAPOD_CLOUD_API_URL`, `DECAPOD_CLOUD_DATASTORE`, and `DECAPOD_CLOUD_PROVIDER` (`DECAPOD_PROPODUS_API_URL` remains a deprecated backwards-compatible alias that emits a structured deprecation warning; no obsolete preview URL default is assumed when unconfigured).

## Required proof and execution provider

`[proof].validation_buildkite_preflights` is a boolean, default false. False runs
the native readiness backend; it does not disable compile, test or CI proof.
True pushes or reuses the exact current Decapod workspace branch commit, waits
for its real required Buildkite checks, and downloads verified execution evidence.
The eventual PR uses that same branch; validation creates no temporary branches. It does not run or collect GitHub Actions; normal
PR workflows on that service remain independent.
`[proof.required_profile]` selects the reviewed repository contract. The Decapod
profile binds its finite source-CI contract; `repo.pr-readiness.v1` binds the
explicit local-proof contract below without hosted-CI or release assurance.
A missing, unknown or changed contract fails readiness; an empty
`commands` list cannot prove completion. Init and initial agent execution
reconcile existing repository contracts, preserve user-authored choices, and
report missing or conflicting obligations for repair. Successful init is not
successful validation. Existing repositories must reconcile their contract and
provide the required capabilities before validate can authorize publication.
A declaration matching the current inventory does not override the controller's
compiled workflow/helper contract. For supported remote source-CI contracts, validation uses the accepted target’s independently verified executor to build and test the candidate, even when candidate helper bytes change. The controller keeps the required graph and final verdict; candidate output cannot authorize itself. `CONTROLLER_CONTRACT_UNSUPPORTED` identifies an unsupported carrier, protocol or accepted executor. Rerunning the same controller, repinning configuration or running a manual build cannot resolve that blocker; use an independently supported controller for this exact contract, and preserve the blocker if none is available. No automatic controller replacement is performed.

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
evaluates that result. In an accepted PR workflow, an agent may merge the
exact validated candidate once required checks, forge reviews and merge
queue rules are satisfied. A repository can require a human review with
`[governance].require_human_pr_review = true`. Direct merge still requires
`[governance].main_merge = true` and a route that permits direct delivery.
Candidate edits cannot expand authority. Release gates remain separate.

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

## Explicit legacy TODO retirement permission

`governance.rbac.legacy_todo_reconcile_roles = ["maintainer"]` grants only
`todo.legacy.reconcile` to actors holding that role in the canonical main
repository's `actor_roles`. It defaults to empty and is separate from journal
repair, maintenance and validation bypass. Worktree-only edits cannot grant it.
The versioned physical recovery command supports empty input/exact canonical
copies only, requires an active local session for apply, and never establishes
task completion or publication readiness. Actor labels and policy files remain
in the local host's trust domain; protect them independently when needed.

## Accepted Security Enforcement Policy (`[security]`)

`[security]` in `.decapod/config.toml` configures repository-level mediation requirements:

- `enforcement_profile`: `"cooperative"` (default backwards-compatible mode; never promoted to kernel-enforced), `"host_mediated"` (requires `observed_host_mediated` or stronger causal witnesses for authored candidate changes), or `"oci_confined"` (requires `observed_oci_isolation` rootless OCI execution with `--network=none`, `--cap-drop=ALL`, `--read-only`, and live runtime inspection).
- `required_action_classes`: explicit list of governed action classes (`workspace_write`, `process_exec`, `network_egress`, `vcs_mutation`, `remote_publication`, `credential_access`).
- `allowed_write_subpaths`: optional repository-relative subpath allowlist enforced by kernel admission.
- `allowed_egress_hosts`: exact non-wildcard host allowlist for mediated network egress (default empty = deny all).
- `require_causal_witness`: always `true` under `host_mediated` and `oci_confined` (cannot be disabled).
- `require_forge_protection`: requires independently verified forge protection for governed remote publication.
- `oci_image`: optional default OCI image for `oci_confined`.

Accepted base policy is authoritative: candidate branches cannot weaken `security.enforcement_profile`, disable `require_causal_witness` or `require_forge_protection`, remove required action classes, widen `allowed_egress_hosts` or `allowed_write_subpaths`, weaken `custody.isolation`, remove `governance.protected_paths` / `governance.approval_categories`, or add `governance.rbac.validation_bypass_roles`.

## Supply-Chain (`[supply_chain]`) and Delivery (`[delivery]`) Policy Sections

- **`[supply_chain]` (`#2451`):** Optional repo-local validation gates (`enabled`, `denied_licenses`, `max_cve_severity` requiring signed VEX exceptions, `require_pinned_dockerfile_digests`, `required_provenance_tiers` per release branch/tag pattern, `provenance_file`, `runtime_binding_file`, `trusted_public_key_hex`). Evaluated during `decapod validate` when `enabled = true`.
- **`[delivery]` (`#2457`):** Optional repo-local `decapod.delivery.policy.v1` declaration (`default_mode` must remain `observe_only`, `global_kill_switch`, and scoped `rules[]` per `(repo_id, ref_pattern, environment)`).

## Agent Routing Preferences (`[agent.routing]`, `#2567`, `#2940`)

Optional repository-level defaults declaring preferred primary, secondary, and tertiary agent harness and model routes. Users may override these defaults locally in Darkmatter UI or inline in prompts (for example `"with antigravity"`). Omitting `[agent]` or `[agent.routing]` is valid with zero warnings and defaults to `orchestrator_policy = "primary_first"`. Routing preferences are strictly advisory and never change Decapod kernel authority.

- **`orchestrator_policy`**: Optional string defaulting to `"primary_first"`. Allowed values: `"primary_first"` (route prompts straight to the configured primary orchestrator agent) or `"explicit_only"` (require explicit per-prompt or local UI harness selection).
- **`primary`, `secondary`, `tertiary`**: Optional route slot tables (`AgentRouteTarget`), each with:
  - `harness`: Required non-empty lowercase ASCII slug matching `[a-z0-9._-]+`. Canonical supported harnesses are `"antigravity"`, `"claude"`, `"codex"`, and `"pincher"` (routing directly to NVIDIA NIM and free open-source endpoints); custom/future lowercase ASCII slugs remain accepted.
  - `model`: Optional non-empty trimmed string identifying the preferred model for that harness.
  - `provider`: Optional lowercase ASCII slug identifying the local/provider API dialect (for example `"openai_compatible"`, `"ollama_compatible"`, or `"custom_loopback"`).
  - `endpoint`: Optional trimmed endpoint URL (`http://` loopback only when `local_only = true`; non-loopback endpoints require `https://` with zero embedded userinfo or fragments).
  - `revision`: Optional non-empty trimmed expected model revision pin.
  - `digest`: Optional canonical `sha256:<64 lowercase hex>` expected model digest pin.
  - `local_only`: Optional boolean; when `true`, fails closed if `endpoint` is non-loopback (`127.0.0.1`, `localhost`, and `[::1]` only).

```toml
[agent.routing]
orchestrator_policy = "primary_first"

[agent.routing.primary]
harness = "antigravity"
model = "gemini-2.5-pro"

[agent.routing.secondary]
harness = "claude"
model = "claude-sonnet-4-5"

[agent.routing.tertiary]
harness = "pincher"
model = "meta/llama-3.3-70b-instruct"
```

## Declarative Project Plugin Pins (`[plugins]`, `#2816`)

Optional repository-level declaration of Marketplace plugins enabled for this project, exact version pins, and explicit canonical provider overrides. Never stores tokens, credentials, or secrets (`MARKET_SYNC_SECRET_FORBIDDEN`).

- **`enabled`**: Optional list of Marketplace listing IDs enabled for this repository (for example `["official.qa-suite", "official.handoff"]`).
- **`pins`**: Optional map of `listing_id = "exact-semver"` version pins synchronized by `decapod plugin sync --repo` without silently altering pins, initiating purchases, or editing user/project configuration.
- **`provider_overrides`**: Optional map of explicit route capability overrides (for example `selective_test = "official.fleet-ops"` to select `official.fleet-ops` `fleet.plan_selective_tests` instead of default `official.qa-suite` `qa.selective_test_plan`).
- **Project-scoped auto-routing:** Legacy extracted CLI/RPC commands auto-route through the governed `decapod.plugin.rpc.v1` host only when the resolved plugin is installed AND explicitly listed in `[plugins].enabled`; preserved `[plugins.pins]` or `[plugins.provider_overrides]` entries alone never activate auto-routing when a plugin is disabled, and globally installed plugins never hijack kernel-only repositories.

```toml
[plugins]
enabled = ["official.qa-suite"]

[plugins.pins]
"official.qa-suite" = "1.0.0"

[plugins.provider_overrides]
selective_test = "official.fleet-ops"
```
