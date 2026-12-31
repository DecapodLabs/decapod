# Extension, Plugin SDK & Marketplace Boundary

Decapod separates external knowledge, search, and infrastructure integrations from the core governance kernel through a **provider-independent, fail-closed extension and observation boundary**. External providers plug in without adding core runtime dependencies, vendor lock-in, or weakening `decapod validate` proof authority.

## Core Guarantees

Every extension and ingested observation is governed by five invariants:

1. **Zero proof authority (`grants_readiness: false`):** Extensions, author-lint reports, conformance reports, offline simulations, Marketplace installs, and ingested observations are strictly advisory. None of them can grant readiness, bypass `decapod validate`, or fabricate verification receipts.
2. **Explicit stage separation:** Decapod keeps `author_lint` (`decapod ext lint`), `conformance` (`decapod ext verify`), `offline_simulation` (`decapod ext simulate`), immutable packaging (`decapod ext package`), and `runtime_admission` (`decapod ext admit`) strictly distinct. Only platform-signed runtime admission authorizes installation or runtime execution.
3. **Confinement bounds:** Extensions run either as sandboxed `wasm32-wasip2` components or over scrubbed stdio JSON-RPC 2.0 (`decapod.plugin.rpc.v1`) without ambient host secrets.
4. **Default-deny egress & canary redaction:** Network egress is denied by default and checked against SSRF, IP-literal, cloud metadata (IMDS), and redirect negative vectors, alongside secret-canary redaction.
5. **Outside-repo binary storage & zero-egress local ingestion:** Installed Marketplace binaries are stored outside both the source repository and `<project>.decapod` sidecars (e.g., `$XDG_DATA_HOME/decapod/marketplace` or `DECAPOD_MARKETPLACE_HOME`). Repository-side ingestion (`decapod observe ingest`) performs zero network egress, rejects raw secrets (`OBSERVATION_SECRET_DETECTED`), and enforces `CHECK(grants_readiness = 0)` at the SQLite DDL layer.

---

## Published Machine-Readable Schemas (`assets/schemas/`)

- `assets/schemas/plugin-rpc-v1.schema.json` — `decapod.plugin.rpc.v1` request, response, and error envelopes (`grants_readiness: false`).
- `assets/schemas/extension-manifest-v1.schema.json` — `decapod.extension-manifest.v1` manifest contract for `wasm_component_wasip2` and `scrubbed_stdio_json_rpc`.
- `assets/schemas/plugin-release-v1.schema.json` — `decapod.plugin-release.v1` multi-target immutable release descriptor (`target`, `arch`, `abi`, `carrier`, `min_runtime`, `api_range`, `size`, `artifact_sha256`, `resource_digests`) and offline review evidence bundle.
- `assets/schemas/plugin-capabilities-v1.schema.json` — `decapod.plugin-capabilities.v1` advisory capability declarations.
- `assets/schemas/marketplace-admission-v1.schema.json` — `decapod.marketplace-admission.v1` structured runtime admission decision.
- `assets/schemas/continuation-observation-v1.schema.json` — `decapod.continuation-observation.v1` interrupted-work observation carried in `observe_delta` params (`project_ref`, `task_ref`, `run_ref`, `logical_step_ref`, and `input_revision` survive retries; `attempt_ref` and `current_generation` change on retry or ownership transfer; missing fields stay explicitly unknown).
- `assets/schemas/continuation-proposal-v1.schema.json` — `decapod.continuation-proposal.v1` strictly inert continuation proposal returned in `observe_delta` result (`next_step | wait | readback | blocker | stop`, `grants_readiness: false`, `side_effects_performed: 0`, rejecting executable commands or mutations via `additionalProperties: false`).
- `assets/schemas/examples/continuation-observe-delta-v1.example.json` — canonical wire fixture for `observe_delta` continuation replay.

---

## Author SDK & Offline Simulator (`decapod ext ...`)

### 1. Open-Source Plugin Example (`wasm32-wasip2` or `scrubbed_stdio_json_rpc`)

Scaffold a deterministic open-source plugin with manifest, capability declaration, and sample `decapod.plugin.rpc.v1` fixture:

```bash
decapod ext init ./my-observer --name acme.ext.observer --carrier stdio --license open
# Or for a WASM Component:
decapod ext init ./my-wasm-observer --name acme.ext.wasm-observer --carrier wasm --license open
```

Run author-lint checks (`stage = "author_lint"`, `authorizes_runtime = false`, `grants_readiness = false`):

```bash
decapod ext lint --manifest ./my-observer/extension-manifest.json
```

Run the adversarial conformance harness (`stage = "conformance"`):

```bash
decapod ext verify --manifest ./my-observer/extension-manifest.json
decapod ext verify --manifest ./my-observer/extension-manifest.json --artifact ./my-observer/bin/plugin.sh
```

The first command and manifest-only `ext.verify` RPC inspect the manifest alone and emit `artifact.sha256_format`. Passing `--artifact` (or `artifact_path` / `artifact_hex` in `ext.verify` RPC) additionally reads the bytes and emits `artifact.sha256_integrity`. Empty files and mismatched bytes fail. These two reports have distinct digests even when both pass.

Exercise the plugin completely offline in the sandboxed simulator:

```bash
decapod ext simulate \
  --manifest ./my-observer/extension-manifest.json \
  --executable ./my-observer/bin/plugin.sh \
  --fixture ./my-observer/fixtures/sample-request.json
```

The simulator:
- Scrubs all ambient environment variables (`env_clear()`), injecting zero host credentials.
- Runs inside a fresh ephemeral temporary directory with zero writes to the active project.
- Refuses production Marketplace store paths and `.decapod/` paths.
- Enforces `resource_bounds.max_wall_ms`, `max_output_bytes`, `grants_readiness: false`, and plaintext secret scanning.
- Always emits `offline_only: true`, `admitted: false`, `authorizes_runtime: false`, and `grants_readiness: false` — it never substitutes for platform-signed runtime admission.

### 2. Closed-Source Compiled Binary Example

Closed-source authors do not need to publish source code. Compile your native binary per target triple (or compile a `wasm32-wasip2` component), scaffold with `--license closed`, test offline with `decapod ext simulate`, and package an immutable `decapod.plugin-release.v1` bundle:

```bash
decapod ext init ./vendor-adapter --name vendor.ext.analyzer --carrier stdio --license closed
# Replace ./vendor-adapter/dist/plugin with your compiled target binary and update artifact_sha256.
decapod ext verify --manifest ./vendor-adapter/extension-manifest.json --artifact ./vendor-adapter/dist/plugin
decapod ext simulate \
  --manifest ./vendor-adapter/extension-manifest.json \
  --executable ./vendor-adapter/dist/plugin \
  --fixture ./vendor-adapter/fixtures/sample-request.json
decapod ext package \
  --manifest ./vendor-adapter/extension-manifest.json \
  --artifact ./vendor-adapter/dist/plugin \
  --target aarch64-apple-darwin \
  --license closed \
  --out ./vendor-adapter/dist/release-bundle.json
```

`decapod ext package` verifies conformance and carrier-to-target compatibility, records exact `size`, `artifact_sha256`, `resource_digests`, and embeds a `review_evidence_bundle` with `platform_signed: false` and `authorizes_runtime: false`.

---

## Runtime Admission (`decapod ext admit` / `ext.admit`)

Neither `decapod ext lint`, `decapod ext verify`, `decapod ext simulate`, nor a publisher-signed manifest authorizes installation or runtime execution.

`decapod ext admit` (and `ext.admit` RPC) emits a `decapod.marketplace-admission.v1` decision enforcing:
- Two independent host-pinned Ed25519 platform trust roots (release pin and grant pin; never accepted from caller flags, manifests, or remote responses; fails closed with `MARKET_ROOTS_UNPROVISIONED` when unprovisioned).
- Cross-check of requested `target` against `manifest.carrier` (`wasm32-wasip2` for `WasmComponentWasip2`, non-WASM OS/arch triple for `ScrubbedStdioJsonRpc`).
- Host plugin API compatibility, declared permission ceilings (`execution_mode` and egress allowlist), monotonic `policy_epoch`, revocation lists, single-use challenge binding, and authenticated account/device binding.
- Exact byte length and SHA-256 verification of the selected artifact bytes.

---

## Public Marketplace Client & Submission Lifecycle (`decapod marketplace ...`)

### Consumer Flow

```bash
decapod marketplace search --query observer
decapod marketplace inspect acme/observer
decapod marketplace login
decapod marketplace library
decapod marketplace install acme/observer
decapod marketplace restore
decapod marketplace update
decapod marketplace pin acme/observer --version 1.2.0
decapod marketplace status
decapod marketplace rollback acme/observer
decapod marketplace remove acme/observer
decapod marketplace logout
```

- **Outside-repo storage:** Binaries and metadata live in `$XDG_DATA_HOME/decapod/marketplace` (or `DECAPOD_MARKETPLACE_HOME`), never inside the project repo or `<project>.decapod`.
- **Zero execution on download:** Downloads stage non-executably with bounded transfer sizes, exact length + SHA-256 + runtime admission verification BEFORE atomic promotion. Corrupt, truncated, revoked, or unauthorized updates abort in staging and keep the prior admissible version active.
- **Offline receipt replay:** Every verified install writes an append-only receipt preserved across `remove`, allowing independent offline verification after uninstall.

### Run a plugin on a project

Use a configured Marketplace endpoint and operator trust roots. Sign in with
the account that acquired the plugin. Inspect the listing and install a
compatible release, or use `decapod marketplace restore <listing_id>` on a
second device. The following example assumes an admitted Handoff release.

```sh
decapod marketplace run official.handoff capabilities
decapod marketplace run official.handoff observe_delta --operation handoff.compile --params - <<'JSON'
{"repo":"example/store","branch":"release","task_id":"demo-42","commits":[{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","subject":"Persist cart items"}]}
JSON
```

Check the installed operations in `response.result` before running the
example. Some plugins also provide a synthetic `first_run` example. Review its
method, operation and parameters as data. The CLI accepts inline JSON or reads
a single JSON value from standard input with `--params -`. The complete RPC
request must fit the host payload limit. A conflicting operation in an already
wrapped payload is rejected.

The result includes a `receipt_id`. Use
`decapod marketplace verify-receipt <receipt_id>` for offline verification.
Running again requires a fresh grant. A receipt does not authorize execution.

### Publisher Submission, Status & Withdrawal Flow

1. Package per-target artifacts offline via `decapod ext package` (`decapod.plugin-release.v1` + `review_evidence_bundle`).
2. Submit the immutable release package and target artifacts to the configured Marketplace review endpoint. Platform review independently verifies conformance, carrier bounds, and target digests, then signs the listed release under the platform release key.
3. Track listing revision status via `decapod marketplace inspect <listing_id>`.
4. Withdrawing a listing or revoking a digest advances the monotonic `policy_epoch`; clients observing the updated epoch mark local installs revoked and refuse rollback to older epochs or revisions.

### SDK Conformance Scope vs. Signed Release Admission (`#2764`)

Manifest-only verification (`decapod ext verify --manifest ...` and `ext.verify` RPC) reports `artifact.sha256_format` for the declared digest. Supplying `--artifact <file>` additionally reports `artifact.sha256_integrity` over the actual bytes (empty files and mismatched bytes fail, and format-only vs. byte-checked reports produce distinct report digests). A conformance report never approves a release or authorizes execution; the separate Marketplace verifier requires an authenticated listed release, a current account grant, and the selected bytes, and fails closed when platform trust roots are unavailable.

List shipped open-source reference infrastructure providers anchored to `decapod.infra.graph.v1` with:

```bash
decapod ext providers
```

---

## Zero-Egress Observation Ingestion (`decapod observe ingest`)

When an external provider or local wrapper collects research, search results, or telemetry outside the kernel, feed the bounded payload into Decapod through `decapod observe ingest`:

```bash
# Ingest from a local JSON file
decapod observe ingest --file observation.json

# Or pipe from a scrubbed external provider wrapper over stdin
provider-wrapper query "rust async cancellation" | decapod observe ingest --stdin
```

- **RPC equivalent:** `observe.ingest`
- **Storage & safety bounds:**
  - Bounded payload size (`<= 256 KiB`) and explicit TTL (`1..=31536000` seconds)
  - Keyed by composite `(extension_id, subject_key)` in lazily initialized local tables with SQLite `CHECK(grants_readiness = 0)`
  - Payloads larger than `4 KiB` are externalized to `storage_components`
  - Raw secrets and credentials are rejected fail-closed (`OBSERVATION_SECRET_DETECTED`)
  - Strictly zero network egress during ingestion; hosted remote backends fail closed (`OBSERVATION_REMOTE_TRANSPORT_DELEGATED`)
