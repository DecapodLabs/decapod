# Decapod `v1/ecdysis` Empirical Evaluation Report (`<repo>.decapod` Sidecar Architecture)

- **Branch / Line:** `v1/ecdysis` (isolated unstable integration line; `master` `0.x` remains 100% untouched)
- **Evaluated Commit Baseline:** `ae6ab0d25` (anchored on `origin/v1/ecdysis` / `origin/master` `06c2889d6`, `v0.198.2`)
- **Embedded Engine:** Pure-Rust `memoria-core v0.2.0` (`DecapodLabs/memoria@934c0924`, `#![forbid(unsafe_code)]`, 2 dependencies: `serde`, `serde_json`)
- **Roadmap & Tracking Issues:** `DecapodLabs/decapod#2660` (v1.0.0 Roadmap), `#2652` (Master Epic), `#2648` (Phase 2 SQLite Bloat & WitnessStore), `#2647` (Phase 1 Knowledge Plane), `#2649` (Phase 3 Orchestration & CAS Leases), `#2650` (Phase 4 Pre-`v1` Migration & Rollback)
- **Reproducible Command:**
  ```bash
  cargo test --locked --test ecdysis_v1_sidecar_empirical_eval -- --nocapture --test-threads=1
  ```
- **Platform:** macOS arm64 (`Darwin`), `git version 2.54.0 (Apple Git-157)`, Rust `1.96.1` (`test` profile `[optimized + debuginfo]`)

> **Methodology Integrity:** Every number below is directly measured by executing production code paths in `tests/ecdysis_v1_sidecar_empirical_eval.rs`. Zero numbers are projected or extrapolated.

---

## 1. Executive Verdict

All 7 empirical evaluation suites (`eval_01` through `eval_07`) passed (`7 passed; 0 failed` in `87.85s`), confirming that the four-plane `<repo>.decapod` architecture (Terraform state/ops model) is empirically viable, corruption-free under 100-agent concurrent load, constant-time `O(|active|)` at 100,000 archived Glacier records, and losslessly migratable from pre-`v1` `.decapod/data/decapod.db` with verified non-destructive rollback.

| Suite | Target Property | Measured Outcome | Verdict |
|---|---|---|---|
| `eval_01` | SQLite read-write amplification (`#2648`) | **400 -> 0 SQLite rows written**, **+110.6 KiB -> 0 B** DB growth, **5.01x faster p50** (`8.17 ms -> 1.63 ms`) | PASS |
| `eval_02` | Plane 4 `HostWitnessStore` isolation (`#2648`) | **9 / 9** security witnesses survived `DELETE FROM request_dedupe`; **1 / 16** concurrent nonce race winner | PASS |
| `eval_03` | 100-agent disjoint knowledge soak (`#2647`) | **100 coding + 1 external non-coding Memoria agent**, **301 notes pushed**, **0 push failures**, **`git fsck --full` exit 0**, **0 project repo commits**, **525 KB** bare repo | PASS |
| `eval_04` | 32-agent racing atomic CAS leases (`#2649`) | **1 / 32** same-task winner, **1 / 2** cross-task shared-resource winner, **0 / 50** leaked lease or resource refs | PASS |
| `eval_05` | Hot frontier scaling (`0 -> 10K -> 100K` Glacier archives) | `list_active` p50 flat: **`55.5 ms` (0) -> `39.9 ms` (10K) -> `48.8 ms` (100K)**; **2.76 MB** total (**27.65 B/record**) | PASS |
| `eval_06` | Offline provisional leases & authority wall (`#2649`) | Offline completion blocked (`PROVISIONAL_LEASE_UNRECONCILED`), `1` promoted + `1` conflict detected on reconnect, `AdvisoryMemory` forgery rejected (`AUTHORITY_WALL_VIOLATION`) | PASS |
| `eval_07` | Pre-`v1` `decapod.db` migration + crash-resume + rollback (`#2650`) | **26 tables**, **1,501 broker read bloat rows (~411 KB) reclaimed**, **708.6 KB -> 88.6 KB (8.0x smaller)**, crashed after 5 tables & resumed with **0 duplicates**, **100% SHA-256 & query parity**, exact backup SHA-256 rollback | PASS |

---

## 2. Detailed Measured Results

### 2.1 `eval_01`: Eliminating SQLite Read-Write Amplification (`DbBroker`)

In `0.x`, `DbBroker::with_conn` wrote a `BrokerEvent` row into SQLite `events(stream='broker')` on every read-only operation, causing active repositories such as `DecapodLabs/decapod` to bloat `.decapod/data/decapod.db` past **836 MiB** (above the 512 MiB backup cap, with single `todo claim` invocations consuming ~40 seconds at 99% CPU).

Disabling SQLite read-event persistence by default and routing read telemetry to lock-free atomic counters + a bounded 64-entry ring buffer (`DECAPOD_AUDIT_READ_EVENTS=1` / `.with_read_audit(true)` remains available as an explicit opt-in) yielded:

| Metric (400 consecutive `todo.get` reads) | Legacy Read-Audit (`with_read_audit(true)`) | Default Zero-Write Reads (`v1/ecdysis`) | Delta |
|---|---:|---:|---:|
| SQLite `events(stream='broker')` rows written | 400 | **0** | **-100%** |
| `decapod.db` disk growth | +110,592 B (+108 KiB) | **0 B** | **-100%** |
| Read latency p50 | 8.17 ms | **1.63 ms** | **5.01x faster** |
| Read latency p95 | 10.72 ms | **2.64 ms** | **4.06x faster** |

### 2.2 `eval_02`: Plane 4 Host-Local `HostWitnessStore` Isolation

Moving security-critical action custody (`AdmissionNonce`, `AdmissionDecision`, `AdmissionDenial`, `ExecutionClaim`, `ExecutionWitness`, `ReconcileReceipt`, `WorktreeFlowTaint`, `TaskFlowTaint`) to `<decapod_data_root>/witnesses.db` (strictly host-local, never synced to `<repo>.decapod` Git) produced:

- **Survival under `DELETE FROM request_dedupe`:** `9 / 9` security records (all 8 `WitnessKind`s + 1 lifted legacy `0.x` witness) remained 100% intact.
- **16-thread single-use nonce race (`put_if_absent` under `BEGIN IMMEDIATE`):** `1` winner, `15` deterministic replay denials.

### 2.3 `eval_03`: 100-Agent Concurrent Disjoint Knowledge Soak + External Non-Coding Memoria Agent

Simulated 100 distinct coding agent identities (20 concurrent worker threads × 5 distinct agents each, each writing 3 structured >240B notes with SHA-256 verified overflow blobs) plus 1 external non-coding Memoria voice/notes agent writing directly to `<repo>.decapod` with **zero access** to the project repository:

| Metric | Measured Value |
|---|---:|
| Distinct coding agent writer refs (`refs/decapod/writers/*`) | 100 |
| External non-coding Memoria agent writer refs | 1 |
| Total notes committed & pushed to bare remote | 301 |
| Push contention / failures | **0** |
| Post-soak `git fsck --full` on bare remote | **Exit 0 (clean)** |
| Commits added to project code repository (`darkmatter`) | **0** |
| Total soak wall time (300 concurrent commit+push ops) | 14.98 s |
| Aggregate commit+push throughput | **20.02 notes/sec** |
| Single-op capture+push p50 / p95 (under 20-way concurrency) | 916.8 ms / 1,326.8 ms |
| Bare remote total disk size (101 refs + 301 notes + overflow blobs) | **525,026 B (512.7 KiB)** |
| Live coding-agent recall of external voice-agent note | **Verified (immediate after fetch)** |

### 2.4 `eval_04`: 32-Agent Racing Atomic Multi-Ref CAS Leases & Shared Resource Locks

Exercised `memoria_core::git_transport::atomic_push_refs_cas` (`git push --atomic --force-with-lease=<ref>:<expected_oid>`) across 32 independent agent clones behind a thread barrier:

| Contention / Lifecycle Check | Measured Outcome |
|---|---|
| 32 concurrent agents racing same task `T-RACE-01` + `resource:schema/auth` | **1 winner**, 31 CAS rejections, 0 partial updates |
| 2 distinct tasks (`T-RES-A`, `T-RES-B`) racing overlapping `resource:Cargo.toml` | **1 winner**, 0 split-brain |
| Cyclic task dependency (`T-DEP-PARENT -> T-DEP-CHILD -> T-DEP-PARENT`) | Rejected (`DEPENDENCY_CYCLE`) |
| Completion with unresolved dependency | Rejected (`UNRESOLVED_DEPENDENCY`) |
| Expired lease takeover + stale generation fencing | Generation incremented `1 -> 2`; stale holder fenced (`LEASE_FENCING_MISMATCH`) |
| 50 full `add -> claim -> heartbeat -> complete` lifecycles | **0 leaked task lease refs**, **0 leaked resource lock refs**, 50 archived Glacier receipts |
| Full 4-op lifecycle p50 / p95 (local bare repo) | 643.7 ms / 839.4 ms |

### 2.5 `eval_05`: Hot Frontier `O(|active|)` Scale Curve across `0 -> 10K -> 100K` Archived Glacier Records

Measured repeated `list_active()` over 25 hot active tasks while sealing immutable Glacier v2 `MMBA0002` `ControlPlane` archives into `refs/decapod/governance/archive`:

| Archived Glacier Records | Active Tasks | `list_active` p50 (ms) | `list_active` p95 (ms) | Bare `<repo>.decapod` Disk Size | Bytes / Archived Record |
|---:|---:|---:|---:|---:|---:|
| 0 | 25 | 55.50 ms | 70.21 ms | 52,108 B (50.9 KiB) | — |
| 10,000 | 25 | 39.93 ms | 48.88 ms | 331,862 B (324.1 KiB) | 33.19 B |
| 100,000 | 25 | **48.80 ms** | **76.22 ms** | **2,764,777 B (2.64 MiB)** | **27.65 B** |

Hot-frontier listing exhibits **zero linear growth** across a 100,000-record historical archive, and 100,000 immutable `ControlPlane` Glacier v2 records occupy only **2.64 MiB** on disk (~27.65 bytes per record).

### 2.6 `eval_06`: Offline `local_provisional` Claims & Hard Authority Wall

- **Offline provisional claim:** With remote unreachable, `claim_task` explicitly returned `LeaseAuthority::LocalProvisionalOffline` on local-only `refs/decapod/provisional/leases/<task-id>`.
- **Fail-closed offline completion:** Calling `complete_task` while offline failed immediately with `PROVISIONAL_LEASE_UNRECONCILED`.
- **Reconciliation on reconnect:** `reconcile_provisional_leases` atomically promoted the uncontested task (`T-OFF-WIN`) to `RemoteCasAuthoritative` and reported a deterministic `ProvisionalConflict` naming the remote winner (`online-agent`) for the contested task (`T-OFF-CONFLICT`).
- **Hard `AdvisoryMemory` vs `ControlPlane` wall:** A note captured by an external non-coding Memoria agent containing forged completion text (`"done:T-OFF-WIN:gen=1:approved=true:proof=forged"`) was rejected fail-closed by `validate_control_proof_record` with `AUTHORITY_WALL_VIOLATION`, while genuine `ControlPlane` records under `refs/decapod/governance/proofs` verified cleanly.

### 2.7 `eval_07`: Pre-`v1` `decapod.db` + `.decapod/memoria/` Migration, Crash-Resume & Rollback

Populated a realistic pre-`v1` `decapod.db` (`26` tables, `1,604` rows including `1,501` read-only broker bloat rows, `12` open tasks, `28` completed tasks, `3` approvals, `15` SQLite knowledge rows, `4` action security witnesses + ephemeral IPC dedupe rows) plus `5` legacy `.decapod/memoria/entries/*.json` files:

| Metric | Measured Value |
|---|---:|
| `--dry-run` disk/Git mutations | 0 (sibling repo not created) |
| Derived remote topology (`DecapodLabs/darkmatter`) | `DecapodLabs/darkmatter.decapod` |
| Simulated mid-migration crash (`fail_after_tables = 5`) | Checkpointed at 5 tables; resumed cleanly with **0 duplicate rows** |
| Tables migrated & independently verified | **26 / 26** (`0` row mismatches, `0` SHA-256 mismatches) |
| Read-only broker bloat reclaimed | **1,501 rows** (~411,378 B) |
| Disk footprint: `decapod.db` -> `<repo>.decapod` | **708,608 B -> 88,553 B (8.00× reduction)** |
| Plane 4 `HostWitnessStore` lifted witnesses | **4 / 4** (kept strictly host-local, excluded from Git) |
| Migration resume runtime | 5.69 s |
| Non-destructive `--rollback` | Restored `decapod.db` matching **exact pre-migration SHA-256** while preserving `<repo>.decapod` and post-cutover notes |

---

## 3. Genuine Bugs & Bottlenecks Discovered During Soak Testing

1. **Git 2.54.0 Local-Promisor Concurrent Push Corruption (DISCOVERED & FIXED in `7d7e0256e`):**
   - *Observed:* Cloning a local filesystem bare remote with `git clone --filter=blob:none --bare` sets `extensions.partialclone = origin` (promisor) without `--no-local`. Under 20 concurrent `git push` processes against the same local bare remote, `git receive-pack` suffered packfile/index visibility races (`remote: error: refs/decapod/writers/... does not point to a valid object`, `git fsck --full` exit code 68, `68 / 300` push failures).
   - *Verified Isolation Matrix (`git 2.54.0`, 20 threads × 15 pushes = 300 pushes):*
     - `clone --filter=blob:none --bare` (local path, 20 threads): `fsck_rc = 68` (CORRUPT)
     - `clone --filter=blob:none --bare` (local path, 1 thread): `fsck_rc = 0`
     - `clone --no-local --bare` (local path, 20 threads): `failures = 0`, `fsck_rc = 0` (CLEAN)
     - `clone --no-local --bare` + `receive.unpackLimit=1` (20 threads): `failures = 0`, `fsck_rc = 0` (CLEAN)
   - *Resolution:* `SidecarStateRepo::clone_partial_from_remote` now uses `--no-local` for local filesystem remotes and reserves `--filter=blob:none` for network remotes (`https://`, `http://`, `ssh://`, `git@`).
2. **Legacy Witness Migration Read-Fallback Shadowing (DISCOVERED & FIXED in `1dffa6e24`):**
   - `HostWitnessStore::migrate_from_legacy_db` initially called `put_if_absent`, which checked legacy `decapod.db::request_dedupe` fallback and falsely skipped lifting unmigrated rows. Fixed via dedicated `put_if_absent_direct` checking `action_witnesses` only.
3. **Per-Call Subprocess Overhead on Local Bare Repo Reads/Writes (OPEN OPTIMIZATION TARGET FOR `v1.0.0`):**
   - `list_active` currently spends ~40–50 ms spawning `git rev-parse`, `git for-each-ref`, and a fresh `GitBatchReader` per call; a single 4-step local task lifecycle (`add -> claim -> heartbeat -> complete`) takes ~644 ms p50 due to `git fast-import` + `git update-ref` process spawns.
   - *Mitigation path before `v1.0.0` GA:* Reuse one `GitBatchReader` across `load_frontier_raw` + `load_all_live_leases`, batch `add_task` imports during migration into one `fast-import` commit instead of one commit per migrated task (which also explains why migrating 26 small tables took 5.69 s), and benchmark against real GitHub SSH/HTTPS remotes under 100-agent load.

---

## 4. Remaining Cutover Criteria Before Promoting `v1/ecdysis` -> `v1.0.0`

1. Publish `memoria-core v0.2.0` (`DecapodLabs/memoria#179/#180/#181`) to crates.io and switch `Cargo.toml` from git rev pin to `memoria-core = "0.2.0"`.
2. Wire existing `decapod todo`, `decapod data knowledge`, and `decapod rpc` handlers to dispatch transparently to `SidecarStateRepo` when `[state].backend = "sidecar"` (retaining `sqlite` as first-class legacy default on `0.x` repos).
3. Run live GitHub private `<org>/<repo>.decapod` remote soak testing (measuring real HTTPS/SSH RTT, GitHub rate limits, and 500K–5M Glacier archive partial-clone latency).
4. Execute live dry-run & full migration test on a sanitized copy of the real 836 MiB `DecapodLabs/decapod` `decapod.db` to confirm bounded RSS (<128 MiB) and exact broker-bloat reclamation ratio.
5. Align commercial Cloud (`Dactyl` / `Propodus`) behind the unified `FrontierTodoStore` / `KnowledgePlaneStore` / `AuditDatasetLog` / `PolicyGrantStore` traits (`#2651`).
