# Model Context Protocol (MCP)

Decapod exposes its CLI, a Decapod-specific structured RPC interface (`decapod rpc --op <op>`), and a **bounded, daemonless local stdio MCP JSON-RPC 2.0 adapter** (`src/decapod/core/agent_interop/mcp.rs`).

## Shipped MCP commands

- `decapod mcp serve [--one-shot] [--max-requests <N>] [--max-frame-bytes <N>] [--framing auto|jsonl|content-length] [--allow-mutations]`: Run the finite local stdio MCP adapter. Exits cleanly on EOF, `--one-shot`, `--max-requests`, or `shutdown` (`INV-DAEMONLESS`).
- `decapod mcp schema [--format json|text]`: Export the deterministic tool and resource schema catalog (`decapod-mcp-stdio`).
- `decapod mcp config [--root <DIR>] [--executable <PATH>]`: Generate a conflict-safe `mcpServers.decapod` configuration entry for host wiring.

## Supported protocol, framing, and bounds

- **Protocol revisions:** `2025-03-26`, `2024-11-05` (fails closed with JSON-RPC `-32602` on unsupported `protocolVersion` values).
- **Transport & framing:** Local process stdio only (`--framing auto`, `jsonl`, or `content-length`). Default caps are `262144` bytes (`256 KiB`) per incoming request frame (`DEFAULT_MAX_FRAME_BYTES`) and `131072` bytes (`128 KiB`) per response (`DEFAULT_MAX_RESPONSE_BYTES`).
- **Lifecycle methods:** `initialize`, `notifications/initialized`, `notifications/cancelled`, `ping`, `shutdown`, `tools/list`, `tools/call`, `resources/list`, and `resources/read`.

## Bounded tools (6) and redacted resources (4)

Read-only tools (available in default read-only transport mode):
1. `decapod_interop_manifest` — Return Decapod's interoperability manifest (optional schema validation).
2. `decapod_interop_negotiate` — Run deterministic fail-closed capability negotiation.
3. `decapod_rules_taxonomy` — Export the 8-domain coding-rule taxonomy and gap matrix.
4. `decapod_overlap_classify` — Classify semantic task-scope overlap into the 6-state matrix.
5. `decapod_envelope_verify` — Evaluate an external governance envelope v1 under local trust policy without importing authority.

Guarded mutating tool:
6. `decapod_governed_mutate` — Denied by default under read-only transport (`read_only_session_denied`). Opt-in `--allow-mutations` enforces the same repository custody gates as CLI/RPC: an authenticated Decapod session (`session_required`), an isolated `.decapod/workspaces/*` worktree (`worktree_isolation_required`), registered `RPC_OPS` membership (`unknown_op`), and fail-closed `cloud_backend_unavailable` refusal for unsupported non-todo store operations under `[repo].backend = "cloud"`.

Redacted read-only resources (`resources/read` blocks path traversal, non-`decapod://` URIs, hidden rubrics, secrets, `.env`, `.db`/SQLite files, and tokens with `resource_denied`):
1. `decapod://manifest` (`application/json`)
2. `decapod://constitution/core/DECAPOD` (`text/markdown`)
3. `decapod://rules/taxonomy` (`application/json`)
4. `decapod://harness/matrix` (`application/json`)

### Grok Build project configuration

In a Git repository initialized with Decapod, install or remove the native read-only server
entry with these commands.

```bash
decapod integration harness install --harness grok-build --native-mcp
grok mcp list --json
decapod integration harness remove --harness grok-build --native-mcp
```

Installation adds or updates only the managed `mcp_servers.decapod` entry in
`.grok/config.toml`. It uses the running executable by default. An override
must be an absolute, executable path without environment substitution.
Before replacing a config, Decapod saves its prior bytes in the private
`.decapod/data/harness-backups/grok-build-project-mcp.toml` file. Removal
preserves unrelated entries and comments, including edits made after
installation. An existing user-owned or edited Decapod entry requires manual
reconciliation. Grok applies its own project trust and config precedence.

Use `decapod integration harness generate --harness grok-build --native-mcp`
to print the entry without changing files. The ordinary Grok RPC package still
uses `.grok/decapod-rpc.json`.
[Grok Build project MCP configuration](https://docs.grok.com/build/features/mcp-servers#project-scope).

## Authority boundary and non-goals

- The MCP adapter is a narrow transport adapter boundary over Decapod's local repository governance kernel; MCP transport state is never authoritative.
- Exposing or invoking MCP tools **does not** prove full code delivery, does not grant remote or vendor authority, and does not waive `decapod validate` or repository custody checks.
- Local stdio protocol conformance is distinct from live vendor-host activation, and cooperative host hooks cannot substitute for independently enforced kernel, OS/container, or forge boundaries.

## Current local handshake

`decapod handshake` records local declarations, scope, proof declarations, document hashes, and a deterministic artifact hash. The hash makes the recorded data tamper-evident; it does not authenticate a model provider, harness, binary, human principal, or organization.

Handshake records also expose identity-adjacent values as `identity_assertions`. Each assertion keeps the claim kind, subject type, asserted value, evidence class, scope, lifecycle fields, authority/verifier slots, verification method, and claim-specific result together. Environment-provided agent and provider values are recorded as `self-declared` with an `unverified` result; they are not promoted to authenticated identity without a configured trust root.

The local session credential establishes repository-local custody and correlation for the current session. It must not be described as provider authentication.

## Related interoperability boundaries

Interoperability contracts and remaining external/hosted verification boundaries are tracked separately: [the interoperability profile](https://github.com/DecapodLabs/decapod/issues/870), [capability negotiation](https://github.com/DecapodLabs/decapod/issues/871), [the native MCP adapter](https://github.com/DecapodLabs/decapod/issues/872), [the A2A adapter](https://github.com/DecapodLabs/decapod/issues/873), [the optional HTTP transport](https://github.com/DecapodLabs/decapod/issues/874), and [identity and provenance](https://github.com/DecapodLabs/decapod/issues/876).
