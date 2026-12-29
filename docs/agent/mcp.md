# Model Context Protocol (MCP)

Decapod exposes its CLI, a Decapod-specific structured RPC interface (`decapod rpc --op <op>`), and a **bounded, daemonless local stdio MCP JSON-RPC 2.0 adapter** (`src/decapod/core/agent_interop/mcp.rs`).

## Shipped MCP commands

- `decapod mcp serve [--one-shot] [--max-requests <N>] [--max-frame-bytes <N>] [--tool-list-bytes <N>] [--framing auto|jsonl|content-length] [--allow-mutations]`: Run the finite local stdio MCP adapter. Exits cleanly on EOF, `--one-shot`, `--max-requests`, or `shutdown` (`INV-DAEMONLESS`).
- `decapod mcp schema [--format json|text]`: Export the deterministic tool and resource schema catalog (`decapod-mcp-stdio`).
- `decapod mcp config [--root <DIR>] [--executable <PATH>]`: Generate a conflict-safe `mcpServers.decapod` configuration entry for host wiring.

## Supported protocol, framing, and bounds

- **Protocol revisions.** `initialize` echoes supported offers `2025-03-26` and `2024-11-05`. For other offers, Decapod returns its newest supported version, `2025-03-26`, so the client can decide whether to continue.
- **Transport & framing:** Local process stdio only (`--framing auto`, `jsonl`, or `content-length`). Default caps are `262144` bytes (`256 KiB`) per incoming request frame (`DEFAULT_MAX_FRAME_BYTES`) and `262144` bytes (`256 KiB`) per response (`DEFAULT_MAX_RESPONSE_BYTES`).
- **Lifecycle methods:** `initialize`, `notifications/initialized`, `notifications/cancelled`, `ping`, `shutdown`, `tools/list`, `tools/call`, `resources/list`, and `resources/read`.
- **Tool discovery pages:** `--tool-list-bytes <N>` lowers the byte limit for complete successful `tools/list` responses. When a listing includes `nextCursor`, pass it as `params.cursor` within the initialized session. Omit the cursor to start a new listing. An invalid or stale cursor returns `-32602`. A complete listing that fits the bound takes one response.

## Request exact tool schemas

The server advertises `decapodlabs.ai/toolDiscovery` under experimental
capabilities. A host that already knows which tools it needs may send
`params._meta["decapodlabs.ai/toolNames"]` as a nonempty array of distinct exact
names on `tools/list`. Send the same names with each continuation. Order comes
from the server registry. Unknown names, aliases, and duplicates return
`-32602`. Regular `tools/list` callers receive the full catalog, paged when it
exceeds the configured response budget.

An exact-name result carries `_meta["decapodlabs.ai/toolRegistry"]` with
`schemaVersion: 1` and a SHA-256 digest of the advertised registry and its
effective server context. A cursor is valid only for its selection and budget
in the same initialized session. Every call still passes its existing session,
checkout, and tool authorization checks.

## Bounded tools (11) and redacted resources (5)

Read-only tools (available in default read-only transport mode):
1. `decapod_interop_manifest` — Return Decapod's interoperability manifest (optional schema validation).
2. `decapod_interop_negotiate` — Run deterministic fail-closed capability negotiation.
3. `decapod_rules_taxonomy` — Export the 8-domain coding-rule taxonomy and gap matrix.
4. `decapod_overlap_classify` — Classify semantic task-scope overlap into the 6-state matrix.
5. `decapod_envelope_verify` — Evaluate an external governance envelope v1 under local trust policy without importing authority.
6. `decapod_inquisition_impact` — Zero-write multi-hop blast-radius interrogation over `decapod.causal-graph.v1` with explicit unmapped-path and structural blind spots.
7. `decapod_inquisition_coverage` — Zero-write 6-bucket epistemic coverage matrix with exact integer denominators and zero synthetic percentages.
8. `decapod_inquisition_root_cause` — Zero-write SDLC causal attribution correlating baseline to failure with ranked competing hypotheses and `CauseUnknown` abstention.
9. `decapod_inquisition_delivery_chain` — Zero-write 8-link end-to-end custody chain grading with deterministic `first_broken_link` pinning.
10. `decapod_inquisition_handoff` — Zero-write, zero-transcript `PortableContextBundle` v2 handoff envelope composition.

Guarded mutating tool:
11. `decapod_governed_mutate` — Denied by default under read-only transport (`read_only_session_denied`). Opt-in `--allow-mutations` enforces the same repository custody gates as CLI/RPC: an authenticated Decapod session (`session_required`), an isolated `.decapod/workspaces/*` worktree (`worktree_isolation_required`), registered `RPC_OPS` membership (`unknown_op`), and fail-closed `cloud_backend_unavailable` refusal for unsupported non-todo store operations under `[repo].backend = "darkmatter"`.

Redacted read-only resources (`resources/read` blocks path traversal, non-`decapod://` URIs, hidden rubrics, secrets, `.env`, `.db`/SQLite files, and tokens with `resource_denied`):
1. `decapod://manifest` (`application/json`)
2. `decapod://constitution/core/KERNEL_ORIENTATION` (`application/json`)
3. `decapod://constitution/core/DECAPOD` (`text/markdown`, resolves via installed Constitution provider or falls back to kernel orientation)
4. `decapod://rules/taxonomy` (`application/json`)
5. `decapod://harness/matrix` (`application/json`)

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
