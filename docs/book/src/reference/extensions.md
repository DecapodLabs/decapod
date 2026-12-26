# Extension & Observation Boundary

Decapod separates external knowledge, search, and infrastructure integrations from the core governance kernel through a **provider-independent, fail-closed extension and observation boundary**. External providers plug in without adding core runtime dependencies, vendor lock-in, or weakening `decapod validate` proof authority.

## Core Guarantees

Every extension and ingested observation is governed by four invariants:

1. **Zero proof authority (`grants_readiness: false`):** Extensions and external observations are strictly advisory. Neither extension execution nor observation ingestion can grant readiness, bypass `decapod validate`, or fabricate verification receipts.
2. **Confinement bounds:** Extensions run either as sandboxed `wasm32-wasip2` components or over scrubbed stdio JSON-RPC (`decapod.plugin.rpc.v1`) without ambient host secrets.
3. **Default-deny egress & canary redaction:** Network egress is denied by default and checked against SSRF, IP-literal, cloud metadata (IMDS), and redirect negative vectors, alongside secret-canary redaction.
4. **Zero-egress local ingestion:** Repository-side ingestion (`decapod observe ingest`) performs zero network egress, rejects raw secrets (`OBSERVATION_SECRET_DETECTED`), and enforces `CHECK(grants_readiness = 0)` at the SQLite DDL layer.

---

## Verifying an Extension Manifest (`decapod ext verify`)

External providers declare their capabilities, runtime confinement, and egress declarations in a `decapod.extension-manifest.v1` JSON manifest. Verify a manifest (and optional artifact) against Decapod's adversarial conformance harness:

```bash
decapod ext verify --manifest path/to/extension-manifest.json
decapod ext verify --manifest path/to/extension-manifest.json --artifact path/to/plugin.wasm
```

The first command and the `ext.verify` RPC inspect the manifest alone. Look for
`artifact.sha256_format` to check the declared digest. The second command also
reports `artifact.sha256_integrity` after reading the file. Empty files and
mismatched bytes fail. These two reports have different digests even when both
pass. A successful byte comparison establishes a match to the declared digest.
It says nothing about the safety or behavior of the binary.

For reports from older hosts, the integrity check could appear even when the
file was omitted. Require the format check and a passing integrity check from
the updated verifier, or recheck the actual bytes with a current host.

A conformance report cannot approve a release or authorize a plugin to run.
The separate Marketplace verifier requires a matching listed release, a current
account grant and the selected bytes. It refuses requests when platform trust
roots are unavailable.

- **What it enforces:**
  - `grants_readiness: false` (fails closed if any manifest or output claims readiness authority)
  - `wasm32-wasip2` or scrubbed stdio JSON-RPC (`decapod.plugin.rpc.v1`) runtime bounds
  - Default-deny HTTPS egress (explicit host allowlists only; rejects IP literals, SSRF/IMDS targets, and unallowlisted redirects)
  - Secret-canary redaction and deterministic canonical digests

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

---

## Plugging In External Knowledge Providers (e.g., Exa)

External search or knowledge providers—such as **Exa**, internal documentation indexes, or custom retrieval services—integrate cleanly without modifying Decapod's core binary or adding vendor SDK dependencies:

1. **Package the provider as a confined adapter:** Wrap the provider behind a `wasm32-wasip2` component or scrubbed stdio JSON-RPC (`decapod.plugin.rpc.v1`) executable accompanied by a `decapod.extension-manifest.v1` manifest declaring only its required HTTPS host and `grants_readiness: false`.
2. **Verify before use:** Run `decapod ext verify --manifest <PATH>` to confirm confinement, default-deny egress, and secret-canary invariants.
3. **Ingest observations with zero kernel egress:** Pass retrieved snippets as bounded JSON payloads into `decapod observe ingest --stdin` (or `--file`). The retrieved context is stored locally as non-authoritative data (`grants_readiness = 0`) that agents can consult during orientation without conferring action authority or affecting `decapod validate` proof gates.
