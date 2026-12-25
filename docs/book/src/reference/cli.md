# CLI Reference

Decapod provides a unified CLI that supports both human-friendly text output and machine-readable JSON.

## Command Aliases

Decapod provides short aliases for common subcommands:
- `v` -> `validate`
- `i` -> `init`
- `t` -> `todo`
- `w` -> `workspace`
- `g` -> `govern`
- `s` -> `session`
- `d` -> `docs`

---

## Core Operations

### `validate` (alias: `v`)
Perform methodology compliance checks.
- `--store <repo|user>`: The task store to validate.
- `--format <text|json>`: Output formatting.
- `--verbose`: Enable detailed per-gate timing.

### `onboarding`
Inspect repository onboarding state strictly read-only with zero mutations and
zero network probes:

```text
decapod onboarding [--dir <path>] [--format text|json]
```

- Reports `decapod.onboarding.v1` with exact Git root, installed Decapod version,
  `state` (`initialized_resume` vs `uninitialized_bootstrap`, never advising
  reinitialization of an existing governed clone), active backend (`local`,
  `state`, or `darkmatter`), existing instruction files to preserve (`AGENTS.md`,
  `CLAUDE.md`, `GEMINI.md`, `CODEX.md`, `.cursorrules`,
  `.github/copilot-instructions.md`), the embedded product field guide reference
  (`docs/agent/product-field-guide.md`), and exact supported next-step commands.

### `init` (alias: `i`)
Bootstrap or manage the Decapod lifecycle.
- `--backend state|darkmatter|local`: Select the logical backend: `state` (**Decapod State**, default for new free installs, offline Git-native `<repo>.decapod` sidecar with zero `decapod.db`, alias `sidecar`), `darkmatter` (**Darkmatter Pro**, account required, legacy alias `cloud`), or `local` (**Decapod Local**, legacy SQLite opt-in). Darkmatter starts or resumes
  managed sign-in through Dactyl and reports pending/account-action/denied
  outcomes as non-success. Setup readiness requires current server authorization.
- `--restart-cloud-signin`: Explicitly start a new flow after an interrupted
  one-time exchange or rejected credential; use with `--backend darkmatter`.
- `--proof`: Prepare configuration without cloud sign-in or a readiness claim.
- `with`: Apply explicit options (non-interactive).
- `clean`: Remove all Decapod state from the directory.
- `--refresh`: Re-open the interactive initialization questionnaire for an
  existing project, preserving current values as defaults and keeping the
  refresh non-destructive. In non-interactive environments it preserves the
  current configuration without prompting.

### `integration`
Preview, reversibly remove, or restore Decapod's repository integration without
deleting project state:

```text
decapod integration preview [--dir <path>] [--format text|json]
decapod integration remove --authorize [--dir <path>] [--format text|json]
decapod integration restore [--dir <path>] [--manifest <path>] [--format text|json]
```

- `preview`: Read-only inspection that performs zero filesystem, Git, SQLite,
  session, or network mutations and reports `generated`, `edited`, `authored`,
  `unknown`, and `active` resources separately.
- `remove`: Requires explicit `--authorize`. Removes only positively owned,
  unchanged generated integration (entrypoints, hooks installed by Decapod,
  `.gitignore` rules, untouched scaffolds) while preserving edited/shared/unknown
  entries, authored instructions/overrides/specs, `.decapod/data/`,
  `.decapod/governance.json`, `*.bak` backups, global config, and credentials.
  Refuses uncertain ownership, symlink replacement, and active-custody conflicts.
  Records `.decapod/integration-restore-manifest.json` atomically before removal.
  Permanent state deletion (`--purge-state`) and protected governance removal
  (`--remove-protected-governance`) remain separate explicit authority boundaries.
- `restore`: Losslessly restores removed generated files and `.gitignore` rules
  from `.decapod/integration-restore-manifest.json` while refusing to overwrite
  symlinks or conflicting newly authored files.

### `capabilities`
Discover the features supported by the current Decapod binary.

### `mcp`
Bounded local stdio MCP JSON-RPC 2.0 adapter and schema/config exporter (see [Model Context Protocol (MCP)](../concepts/mcp.md)):
- `decapod mcp serve [--one-shot] [--max-requests <N>] [--max-frame-bytes <N>] [--tool-list-bytes <N>] [--framing auto|jsonl|content-length] [--allow-mutations]`: Run the daemonless stdio MCP adapter (`2025-03-26`, `2024-11-05`; read-only by default; `--allow-mutations` still enforces active session and `.decapod/workspaces/*` custody). Use `--tool-list-bytes` to set a smaller byte budget per tool discovery page.
- MCP hosts can request specific schemas with the experimental
  `decapodlabs.ai/toolNames` metadata on `tools/list`. The server validates
  exact names and applies the same byte and cursor limits for each page.
- `decapod mcp schema [--format json|text]`: Export the deterministic 6-tool / 4-resource catalog.
- `decapod mcp config [--root <DIR>] [--executable <PATH>]`: Generate a conflict-safe host MCP server configuration entry.

### `a2a`
Bounded A2A Agent Card, fail-closed handoff validator, and opt-in authenticated loopback HTTP adapter (not a hosted A2A task server; see [BYOA & Interoperability](../concepts/interoperability.md)):
- `decapod a2a card [--format json|text]`: Emit the Agent Card advertising only executable local governance skills.
- `decapod a2a handoff (--input <FILE> | --json <JSON>)`: Validate a bounded task/handoff envelope against local repository ground truth (`imported_authority_granted: false`).
- `decapod a2a serve` / `decapod a2a send`: Opt-in authenticated loopback HTTP handoff exchange bounded by `--max-requests` (`INV-DAEMONLESS`).

### `cloud`
Optional **Darkmatter** credential and project operations. These commands do
not enable cloud storage or change the free offline default (`state` for new installs, or existing `local` configs).

- `cloud login`: the agent starts or resumes the repository's saved sign-in
  flow and checks current repository access.
- `cloud login --restart`: the agent explicitly starts a fresh sign-in after
  an expired, revoked, or uncertain exchange, preserving the interrupted task
  and its operation ID. An uncertain exchange is never replayed.
- `cloud status`: inspect private phase, credential presence, and expiry without
  network I/O or printing a token. `server_readiness` remains `not_checked`.
  See [Darkmatter sign-in and task access](propodus.md) for live confirmation.

### Local database maintenance

These commands apply only to the canonical local `.decapod/data/decapod.db`
store and are explicit operator workflows:

```text
decapod data db verify
decapod data db backup --destination <unused-database-path>
decapod data db recover --preserve-original-at <unused-sibling-archive-path>
```

`verify` is read-only and reports Dactyl v0.10.0 integrity metadata. `backup`
uses Dactyl's online SQLite backup, so a WAL source is captured without
copying live `-wal`/`-shm` files into the destination. `recover` performs the
verified logical dump/reload only when explicitly requested; it preserves the
original, atomically publishes the replacement, rolls back on failure when
possible, and reports rollback failure distinctly. Recovery returns DELETE
journal mode while retaining application data and relevant SQLite metadata.

Do not run recovery while writers or same-process Dactyl connections are open.
The Decapod sidecar lock bounds contention between cooperating Decapod
processes, but it cannot coordinate arbitrary external SQLite writers or
unreliable filesystems/mounted storage. No command repairs a store
automatically, including startup, validation, event append, or connection
creation. JSON diagnostics distinguish `healthy`, `unavailable`, `locked`,
`corrupt`, `unsupported`, `recovery_failed`, and
`recovery_rollback_failed`; inspect `failure_code` for Dactyl's precise code.

---

## Workspace Management (alias: `w`)

### `workspace ensure`
Create or enter an isolated task worktree.
- `--branch <name>`: Provide a custom branch name.
- `--container`: Wrap the workspace in a Docker container.

### `workspace status`
Display active workspaces, their owners, and their current state.

### `workspace publish`
Prepare and bundle changes from an isolated workspace for promotion (PR/merge).
The promotion push is fast-forward-only. Decapod never force-pushes a governed
workspace branch. A non-fast-forward rejection is a blocker: reconcile the
remote divergence, rerun validation, and retry publication rather than rewriting
shared history.

---

## Task Tracking (alias: `t`)

### `todo list`
List tasks from the backlog.
- `--status <open|claimed|done|archived>`: Filter by state.
- `--category <name>`: Filter by task category.

### `todo claim`
Lock a task for active implementation.
- `--id <task-id>`: The specific ULID of the task.
- `--mode <exclusive|shared>`: Set the locking mode.

### `todo done`
Complete a work unit and generate proof artifacts.
- `--id <task-id>`: The task to close.
- `--validated`: Capture a cryptographic proof baseline of the changes.

---

## Governance & Subsystems (alias: `g`)

### `govern policy`
Classification and approval for high-risk actions.

### `govern health`
Claims, proofs, and system-wide integrity status.

### `govern artifacts`

Manage the single `.decapod/governance.json` document through logical sections:
Populate in dependency order: stable PR identity, intent/scope plan, current claims
and planned checks, work/evidence trajectory, validation, then staged-material
checkpoints. Record meaningful boundaries throughout the work, not only at completion.


- `migrate`: losslessly import legacy split files; reads never migrate implicitly.
- `begin-pr --id <change> --base-branch <branch>`: start an explicit PR boundary
  after verifying discarded evidence is recoverable from Git.
- `claim --id <id> --statement <text> --falsifier <text> --status <status>`:
  record a current-PR claim; status is `open`, `supported`, `refuted`, or `blocked`.
  Repeat `--proof-ref <ref>` for evidence; support requires proof.
- `resolve-obligation --id <id> --resolution <text> --proof-ref <ref>`:
  explicitly retire a carried obligation with one or more proof references.
- `checkpoint --id <unique-id> --summary <text> [--proof-ref <ref>]`: bind staged
  authored material and logical governance inputs. Stage the updated governance
  document afterward and commit both.
- `status`: read current normalized state without creating runtime state.
- `verify-checkpoints --base-branch <ref> [--head-ref HEAD]`: read-only verification
  of exact-material checkpoints across the full commit graph.
- `reconcile-merge`: reconcile a Git-merged `.decapod/governance.json` journal from
  immutable commit ancestry (`HEAD`, `MERGE_HEAD`, `merge-base --all`) without
  turning failed or missing proof into a passing result.
- `inventory [--base-branch <branch>]`: inspect logical sections, semantic
  currency, and PR participation. `--repair` initializes absent empty claims;
  `--claims-note <text>` records a current-PR checkpoint; `--compact` preserves
  legacy semantics while normalizing storage. Existing evidence is not overwritten.

Research claims are separate from Health Engine claims in `.decapod/data/decapod.db`.

### `govern capsule query`
Perform a deterministic query over the embedded constitution.
- `--topic <name>`: The subject of inquiry.
- `--scope <scope>`: The context boundary (e.g., "interfaces").

### `setup laya`

Explicitly install/verify the pinned external cache and register private native
runtime pins. Supports `--cache-directory`, `--runtime`, `--cpu-runtime`,
`--offline` and `--check-updates`. See the [assessment contract](../../../laya-readiness.md).
