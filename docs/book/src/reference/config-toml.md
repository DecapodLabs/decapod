# Configuration Reference

Decapod project policy is defined in `.decapod/config.toml`. This file should be committed to source control and is the primary mechanism for humans to communicate global rules to agents.

## The `[init]` Section

Governs the behavior of the `decapod init` command.

| Key | Type | Default | Description |
|---|---|---|---|
| `specs` | bool | `true` | If true, scaffolds living documentation under `.decapod/managed/specs/`. |
| `diagram_style` | enum | `"ascii"` | Preferred style for generated architecture diagrams (`"ascii"` or `"mermaid"`). |
| `entrypoints` | list | `[...]` | The agent entrypoint files to maintain (e.g., `AGENTS.md`, `CLAUDE.md`). |

## The `[repo]` Section

Defines the operational policy and metadata for the repository.

| Key | Type | Default | Description |
|---|---|---|---|
| `product_name` | string | `None` | The canonical name of the software product. |
| `product_summary` | string | `None` | A high-level description of the product's purpose. |
| `architecture_direction` | string | `None` | The intended architectural style (e.g., "monolithic", "event-driven"). |
| `product_type` | string | `None` | Categorization (e.g., "cli", "library", "service"). |
| `done_criteria` | string | `None` | The global definition of "done" that all work must satisfy. |
| `primary_languages` | list | `[]` | The primary programming languages used in the repository. |
| `detected_surfaces` | list | `[]` | Entrypoints and interfaces detected in the repo (e.g., "cargo", "npm"). |
| `external_tracker` | bool | `false` | Whether Decapod should expect and validate external issue references. |
| `container_workspaces` | bool | `true` | If true, Decapod will strongly encourage/enforce Docker isolation for worktrees. |
| `backend` | enum | `"state"` (new `init`) / `"local"` (legacy configs omitting key) | Storage backend for the project governance store (`"state"` default for new free installations using sibling `<repo>.decapod` Git sidecar with zero `decapod.db`, `"darkmatter"` for Pro hosted sharing with `"cloud"` accepted for compatibility, or `"local"` for legacy SQLite opt-in). Darkmatter uses the binary-owned service endpoint and GitHub origin identity. |

Cloud service details are intentionally not project configuration. Decapod
owns the Darkmatter deployment defaults in the binary, derives `repo_id` from
the GitHub `origin`, and keeps credentials machine-local. Explicit overrides
use `DECAPOD_CLOUD_API_URL` (`DECAPOD_PROPODUS_API_URL` is a deprecated
compatibility alias).

## Schema Versioning

Decapod uses a `schema_version` key at the root to ensure forward and backward compatibility as the governance kernel evolves.

```toml
schema_version = "1.0.0"

[init]
specs = true
diagram_style = "mermaid"

[repo]
product_name = "decapod"
container_workspaces = true
done_criteria = "Validate passes and all unit tests are green."
```

## Exceptional RBAC operations

The main repository's `.decapod/config.toml` owns exceptional permissions;
candidate worktrees cannot grant them by editing their own config. Defaults
deny all exceptional operations. Example:

```toml
[governance.rbac]
journal_repair_roles = ["maintainer"]
validation_bypass_roles = [] # set to ["maintainer"] only for reviewed exceptions

[governance.rbac.actor_roles]
operator = ["maintainer"]
```

Callers must hold an explicitly pre-established authenticated session for the
configured local actor role label (privileged or reserved identities never
auto-acquire sessions). These are **cooperative local role labels**, not
cryptographic authentication; the local developer trusts their own workspace, and a process that can edit the main configuration
or assert another actor label remains inside the local trust boundary. Protect
the config with human review and file-system access controls. For repository
policy transitions, humans decide out-of-band (signed Ed25519 receipt, live
maintainer GitHub PR approval, or Darkmatter decision) and requesting agents
consume the verified receipt via `decapod govern policy consume`.

In Darkmatter mode, these local role labels never authorize remote operations. The cloud
backend authenticates the session bearer and resolves repository roles using
server-owned grants. Contributor, maintainer, owner, and expiring contractor
delegation are backend policy, not self-selected agent names. Decapod Local
operation is free, works offline, and does not require a cloud account.

`decapod todo journal checkpoint --accept-historical-gap TASK_A --accept-historical-gap TASK_B --reason "reviewed historical range"`
requires `todo.journal.repair` permission. The entire batch, each bounded
acceptance event and its subsequent transition checkpoints commit together.
Non-selected historical gaps and unrelated divergences still block recovery.

Plain `decapod validate` always runs required validation. Only an explicitly
granted `validate.bypass` permission allows
`decapod validate --bypass-validation --bypass-reason "reviewed exception"`.
This writes an audit event and returns `status=bypassed` with
`proof_ready=false` and `publication_ready=false`. It does not create a
passing validation receipt, satisfy `qa verify`, bypass CI, or authorize
publication. The publisher and proof verifier still require real evidence.

## Laya post-proof readiness

`[laya] mode = "disabled"` is the default. Enabled modes use the reviewed
`model_manifest_digest` and assess only after current deterministic proof.
Set `mode = "advisory"` to record an assessment without adding a readiness
condition. An unavailable runtime produces an `unavailable` receipt and leaves
current proof intact. Set `mode = "required"` to add a valid affirmative
assessment to the readiness conditions. Accepted required policy governs
candidate branches. Per-run assessment receipt identifiers are excluded from
verification replay hashes. Receipt decisions, material, configuration, and
governance bindings remain significant.
