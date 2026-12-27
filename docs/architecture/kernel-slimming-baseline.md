# Slim Local Kernel & Constitution Extraction Baseline (`#2766`, `#2767`)

This document records the measured pre-change and post-change baseline for slimming the default local Decapod kernel (`#2766`) and extracting the large embedded engineering doctrine corpus behind a signed, versioned Constitution content provider (`#2767`).

All measurements below were collected on the same host, target triple, toolchain, and Cargo profile (`--release`, default features `["supabase-cloud"]`) comparing the accepted `origin/master` baseline (`dad61577dbad74f2020531f17de347e576af3270`, `v0.204.1`) against the slim local kernel candidate.

## Measurement Environment

- **Target / Host:** `aarch64-apple-darwin`
- **Toolchain:** `rustc 1.100.1 (20ddd0171 2026-11-25)` / `LLVM 23.1.7`
- **Baseline Revision:** `dad61577dbad74f2020531f17de347e576af3270` (`v0.204.1`)
- **Default Cargo Features (Pre & Post):** `default = ["supabase-cloud"]`
- **Opt-In Compatibility / Rollback Features (Post, Default OFF):**
  - `legacy-bundled-plugins = ["dep:tiktoken-rs"]`
  - `bundled-constitution = []`

## Pre-Change vs. Post-Change Measurements

| Metric | Pre-Change (`v0.204.1` Baseline) | Post-Change (Slim Local Kernel) | Delta |
| --- | ---: | ---: | ---: |
| `target/release/decapod` binary size | `48,700,272` B (`46.44 MiB`) | `44,153,072` B (`42.11 MiB`) | **`-4,547,200` B (`-4.34 MiB`, `-9.34%`)** |
| Release `libdecapod.rlib` size | `568,663,968` B (`542.32 MiB`) | `524,541,592` B (`500.24 MiB`) | **`-44,122,376` B (`-42.08 MiB`, `-7.76%`)** |
| Generated `$OUT_DIR/constitution_compressed.rs` | `4,743,542` B (`4.52 MiB`) | `577,317` B (`563.79 KiB`) | **`-4,166,225` B (`-3.97 MiB`, `-87.83%`)** |
| Embedded constitution raw JSON payload | `3,082,692` B (`241` doctrine nodes) | `4,162` B (`core/KERNEL_ORIENTATION`) + `6,738` B (`241` directive IDs only) | **`-3,071,792` B (`-99.65%`)** |
| Embedded working agent API docs (`docs/agent/*.md`) | `289,900` B (`12` files) | Retained intact (`12` files) | `0` files dropped |
| `decapod constitution list` output | `230` lines (`241` nodes) | `2` lines (`core/KERNEL_ORIENTATION` only) | **`-228` lines** |
| Unique crates (`cargo tree --prefix none \| sort -u`) | `244` | `239` | **`-5` crates** |
| `tiktoken-rs` release rlib & BPE vocabs | `8,188,168` B (`7.81 MiB`, `tiktoken-rs v0.9.1`) | **`0` B** (absent from `cargo tree`, `0` binary symbols, `0` BPE vocab strings) | **`-8,188,168` B (`-100%`)** |
| Advertised subsystems (`capabilities --format json`) | `12` | `9` (`lcm`, `map`, `eval` removed) | **`-3` subsystems** |
| Advertised capabilities (`capabilities --format json`) | `158` | `159` (`-1` `eval.gate`, `+2` `constitution.kernel_orientation`, `constitution.provider.status`) | `+1` net (all kernel-backed) |
| Active default compiled plugin modules (`src/decapod/plugins/`) | `28` (`46,849` LOC) | `10` mandatory kernel (`26,490` LOC) | **`-18` modules (`-20,359` LOC)** |

### Removed Default Dependencies (`cargo tree` Diff)

Dropping `tiktoken-rs` from the default feature set removes 5 dependency-tree entries from the default slim kernel and from `MODULE.bazel.lock`:

- `tiktoken-rs v0.9.1` (optional via `legacy-bundled-plugins`)
- `bstr v1.12.3`
- `lazy_static v1.5.0`
- `rustc-hash v1.1.0`
- Duplicate `fancy-regex v0.13.0` feature edge

Verification on the built slim release binary:

- `nm -gU target/release/decapod | grep -i tiktoken` -> `0` matches
- `strings target/release/decapod | grep -i 'cl100k_base|o200k_base|p50k_base'` -> `0` matches
- `cargo tree -i tiktoken-rs` -> `did not match any packages`

## Complete 28-Module Plugin Classification (`src/decapod/plugins/`)

| Module | LOC | Classification | Default Slim Kernel | Notes & Kernel Boundary |
| --- | ---: | --- | --- | --- |
| `policy.rs` | `2,706` | **Mandatory Kernel** | Compiled | Risk-zone policy, approvals, revocations, transition receipts |
| `verify.rs` | `4,602` | **Mandatory Kernel** | Compiled | `qa verify` commit-bound proof and recovery |
| `container.rs` | `2,775` | **Mandatory Kernel** | Compiled | Ephemeral container workspace execution (`auto container`) |
| `health.rs` | `2,690` | **Mandatory Kernel** | Compiled | Kernel health/proof-cache checks |
| `doctor.rs` | `474` | **Mandatory Kernel** | Compiled | Non-initializing repository diagnostics (`system doctor`) |
| `memoria_bridge.rs` | `3,283` | **Mandatory Kernel** | Compiled | Local Memoria repository sidecar bridge |
| `knowledge.rs` | `6,196` | **Mandatory Kernel** | Compiled | Repository-scoped knowledge store (`data knowledge`) |
| `federation.rs` | `3,139` | **Mandatory Kernel** | Compiled | Commitment-replay & federation proof graph (`data federation`) |
| `federation_ext.rs` | `339` | **Mandatory Kernel** | Compiled | Federation provenance extension |
| `heartbeat.rs` | `113` | **Deleted (Dead)** | Removed | Deprecated dead module with 0 callers; invocation returns `DEPRECATED_COMMAND_REMOVED` |
| `eval.rs` | `7,008` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `qa eval`; decoupled from `validate.rs` and `workspace.rs` |
| `decide.rs` | `3,307` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `decide`; read-only `core::decide_compat` retained in kernel for historical provenance replay |
| `aptitude.rs` | `2,581` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `data aptitude`; soft hook in `core/todo.rs` decoupled |
| `ambient_learning.rs` | `1,257` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | Optional ambient recall; `Option<>` hook in `core/todo.rs` |
| `internalize.rs` | `1,181` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `context internalize`; lightweight manifest check retained in `validate.rs` |
| `reflex.rs` | `1,168` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `auto reflex` |
| `lcm.rs` | `765` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `context lcm`; decoupled from `validate.rs` |
| `cron.rs` | `599` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `auto cron` |
| `primitives.rs` | `505` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `govern primitives`; decoupled from `validate.rs` |
| `selective_test.rs` | `406` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | Decoupled from `core/inquisition/impact.rs` with static fallback |
| `knowledge_outcome.rs` | `346` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | Optional outcome measurement module |
| `map_ops.rs` | `329` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `data map` |
| `context.rs` | `270` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `data context`; sole owner of optional `tiktoken-rs` dependency |
| `workflow.rs` | `212` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `auto workflow` |
| `watcher.rs` | `205` | **Mandatory Kernel** | Compiled | Integrity watchlist sweep paired with `health` (`decapod govern watcher run`) |
| `archive.rs` | `137` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `data archive` |
| `feedback.rs` | `135` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `auto feedback` |
| `gatling.rs` | `93` | **Extracted Optional Plugin** | Gated (`legacy-bundled-plugins`) | `qa gatling` |

Core mandatory prompt safety (`src/decapod/core/agent_eval.rs`, `decapod eval --stdin --format json`) remains unconditionally compiled and enforced in the slim kernel.

## Constitution Extraction & Provider Contract (`#2767`)

- **Always-embedded slim payloads:**
  - `assets/kernel_orientation.json` (`core/KERNEL_ORIENTATION`, `4,162` B) with deterministic SHA-256 digest (`assets::kernel_orientation_sha256()`) and version (`assets::kernel_orientation_version()`).
  - `docs/agent/*.md` (`12` working agent API orientation docs, always served by `decapod docs ingest`).
  - `CHANGELOG.md` embedded release-awareness slice (`decapod docs changelog`).
  - `assets/constitution_directive_ids.json` (`6,738` B, sorted historical directive ID strings only, zero doctrine prose) so existing repositories carrying `.decapod/OVERRIDE.md` directives against historical IDs continue validating offline without requiring the 3.08 MB doctrine corpus.
- **Versioned Constitution Content Provider (`src/decapod/core/constitution_provider.rs`):**
  - Speaks `decapod.plugin.rpc.v1` over scrubbed-environment, bounded-output stdio JSON-RPC (`constitution.info`, `constitution.list`, `constitution.get`, `constitution.search`, `constitution.links`).
  - Enforces compiled executable admission with Ed25519 signature verification (`ring::signature::ED25519`), strict refusal of loose `.json`/`.md`/`.toml`/script files and symlinks (`CONSTITUTION_PROVIDER_LOOSE_FILE_FORBIDDEN`, `CONSTITUTION_PROVIDER_UNSIGNED_OR_INVALID`), `verify_extension_manifest`, local revocation enforcement (`CONSTITUTION_PROVIDER_REVOKED`), and strict schema/scope/size/data-only validation (`CONSTITUTION_PROVIDER_DATA_ONLY_VIOLATION`).
  - Supports per-project pinning in `.decapod/config.toml` under `[constitution]` (`provider_id`, `pinned_version`, `pinned_content_sha256`, `required`, `plugin_path`). When a pinned provider is missing, mismatched, or revoked, Decapod never silently substitutes another version (`CONSTITUTION_PROVIDER_PIN_MISMATCH`, `CONSTITUTION_PROVIDER_MISSING`) and blocks only Constitution-dependent reads while keeping kernel-only work operational.
  - Supports atomic install, upgrade, rollback, revocation, and uninstall (`install_or_upgrade_provider`, `rollback_provider`, `revoke_provider`, `uninstall_provider`).

## Compatibility, Migration & Reversible Rollback

- **Zero-plugin offline workflow:** Clean and upgraded repositories with zero plugins installed complete `decapod docs ingest`, `decapod session acquire`, `decapod rpc --op agent.init`, `decapod todo`, `decapod workspace ensure`, `decapod rpc --op context.resolve`, `decapod validate`, commit-bound receipts, historical provenance replay (`core::decide_compat`), and export/recovery completely offline.
- **Typed migration diagnostics:** Invoking a removed optional plugin CLI command or RPC op (`decide`, `context lcm`, `auto cron`, `qa eval`, `data context`, etc.) emits structured `OPTIONAL_PLUGIN_NOT_INSTALLED` (or `DEPRECATED_COMMAND_REMOVED` for `heartbeat`) with exact plugin ID and migration instructions rather than silent no-ops or generic parser errors (`src/decapod/core/extracted_plugins.rs`).
- **Reversible legacy compatibility build:** Maintainers and legacy-compatibility harnesses can re-enable all 18 extracted plugins and the bundled 241-node constitution corpus at compile time without git-history rewrites via:
  ```bash
  cargo build --release --features legacy-bundled-plugins,bundled-constitution
  ```
