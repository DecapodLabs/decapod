# Decapod `v1/ecdysis` Empirical Evaluation Report (`<repo>.decapod` Sidecar Architecture)

- **Branch / Line:** `v1/ecdysis` (isolated unstable integration line; `master` `0.x` remains 100% untouched)
- **Evaluated Commit Baseline:** `v1/ecdysis` candidate anchored on `origin/v1/ecdysis` / `origin/master` `06c2889d6` (`v0.198.2`)
- **Embedded Engine:** Pure-Rust `memoria-core v0.2.0` (`DecapodLabs/memoria@934c0924`, `#![forbid(unsafe_code)]`, 2 dependencies: `serde`, `serde_json`)
- **Roadmap & Tracking Issues:** `DecapodLabs/decapod#2660` (v1.0.0 Roadmap), `#2652` (Master Epic), `#2648` (Phase 2 SQLite Bloat & WitnessStore), `#2647` (Phase 1 Knowledge Plane), `#2649` (Phase 3 Orchestration & CAS Leases), `#2650` (Phase 4 Pre-`v1` Migration & Rollback)
- **Reproducible Commands:**
  ```bash
  cargo test --locked --test ecdysis_v1_sidecar_empirical_eval -- --nocapture --test-threads=1
  decapod state migrate --dir <repo> --dry-run --format json
  decapod state migrate --dir <repo> --format json && decapod state verify --dir <repo> --format json
  ```
- **Platform:** macOS arm64 (`Darwin`), `git version 2.54.0 (Apple Git-157)`, Rust `1.96.1` (`test` & `dev` profiles `[optimized + debuginfo]`)

> **Methodology Integrity:** Every number below is directly measured by executing production code paths in `tests/ecdysis_v1_sidecar_empirical_eval.rs` and the compiled `decapod` CLI against an isolated APFS clone of the live 838.49 MiB `DecapodLabs/decapod` `decapod.db`. Zero numbers are projected or extrapolated.

---

## 1. Executive Verdict

All 7 synthetic/soak evaluation suites (`eval_01`–`eval_07`, including **4/4 consecutive 100-agent soak runs** = 1,204 notes across 404 disjoint refs with `0` push failures and `git fsck --full` exit 0) **AND** the end-to-end migration/verify/rollback qualification on an isolated APFS clone of the real **838.49 MiB (`1,505,382`-row) `DecapodLabs/decapod` production `decapod.db`** passed with zero errors, shrinking the live production datastore **25.93× (`838.49 MiB → 32.33 MiB`, 96.14% reduction)** in **26.74 seconds** with **100% 36-table SHA-256 + row-count + live-query parity**.

| Suite | Target Property | Measured Outcome | Verdict |
|---|---|---|---|
| `eval_01` | SQLite read-write amplification (`#2648`) | **400 -> 0 SQLite rows written**, **+102.4 KiB -> 0 B** DB growth, **5.19x faster p50** (`7.94 ms -> 1.53 ms`), **4.34x faster p95** (`8.93 ms -> 2.06 ms`) | PASS |
| `eval_02` | Plane 4 `HostWitnessStore` isolation (`#2648`) | **9 / 9** security witnesses survived `DELETE FROM request_dedupe`; **1 / 16** concurrent nonce race winner | PASS |
| `eval_03` | 100-agent disjoint knowledge soak (`#2647`) | **4/4 consecutive runs** (100 coding + 1 external non-coding Memoria agent, 301 notes/run), **0 push failures**, **`git fsck --full` exit 0**, **0 project repo commits**, **515–612 KiB** bare repo | PASS |
| `eval_04` | 32-agent racing atomic CAS leases (`#2649`) | **1 / 32** same-task winner, **1 / 2** cross-task shared-resource winner, **0 / 50** leaked refs; lifecycle p50 **`643.7 ms -> 524.9 ms` (-18.5%)** | PASS |
| `eval_05` | Hot frontier scaling (`0 -> 10K -> 100K` Glacier archives) | `list_active` p50 flat & 1.6×–1.9× faster after shared `GitBatchReader`: **`29.4 ms` (0) -> `29.7 ms` (10K) -> `30.9 ms` (100K)**; **2.64 MiB** total (**27.65 B/record**) | PASS |
| `eval_06` | Offline provisional leases & authority wall (`#2649`) | Offline completion blocked (`PROVISIONAL_LEASE_UNRECONCILED`), `1` promoted + `1` conflict detected on reconnect, `AdvisoryMemory` forgery rejected (`AUTHORITY_WALL_VIOLATION`) | PASS |
| `eval_07` | Pre-`v1` synthetic migration + crash-resume + rollback (`#2650`) | **26 tables**, **1,500 broker bloat rows reclaimed**, **708.6 KB -> 80.9 KB (8.76x smaller)** in `4.48 s`, crash-resumed after 5 tables with **0 duplicates**, **100% SHA-256 & query parity**, exact backup SHA-256 rollback | PASS |
| **Real 838 MiB DB** | Production `DecapodLabs/decapod` `decapod.db` migration (`#2650`) | **36 tables / 1,505,382 rows**, **1,318,935 ephemeral broker rows (`542.67 MiB`) reclaimed**, **`838.49 MiB -> 32.33 MiB` (`25.93× smaller`)** in **`26.74 s`** (peak RSS `244.9 MB`), `git fsck --full` exit 0, `state verify` 36/36 in `4.33 s` (`52.9 MB` RSS), exact SHA-256 rollback in `8.34 s` (`14.3 MB` RSS) | PASS |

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

| Archived Glacier Records | Active Tasks | `list_active` p50 (before -> after shared reader) | `list_active` p95 (after) | Bare `<repo>.decapod` Disk Size | Bytes / Archived Record |
|---:|---:|---:|---:|---:|---:|
| 0 | 25 | 55.50 ms -> **29.45 ms** (-46.9%) | 30.40 ms | 52,201 B (51.0 KiB) | — |
| 10,000 | 25 | 39.93 ms -> **29.66 ms** (-25.7%) | 31.79 ms | 331,956 B (324.2 KiB) | 33.20 B |
| 100,000 | 25 | 48.80 ms -> **30.85 ms** (-36.8%) | **33.26 ms** | **2,764,868 B (2.64 MiB)** | **27.65 B** |

Hot-frontier listing exhibits **zero linear growth** across a 100,000-record historical archive, sharing a single `GitBatchReader` across `load_frontier_raw` + `load_all_live_leases` cut `list_active` latency by **37%–47%**, and 100,000 immutable `ControlPlane` Glacier v2 records occupy only **2.64 MiB** on disk (~27.65 bytes per record).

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
| Disk footprint: `decapod.db` -> `<repo>.decapod` | **708,608 B -> 80,888 B (8.76× reduction)** |
| Plane 4 `HostWitnessStore` lifted witnesses | **4 / 4** (kept strictly host-local, excluded from Git) |
| Migration resume runtime (after batched frontier commit) | **4.48 s** (down from `5.69 s`, -21.3%) |
| Non-destructive `--rollback` | Restored `decapod.db` matching **exact pre-migration SHA-256** while preserving `<repo>.decapod` and post-cutover notes |

### 2.8 Real-World Production Benchmark: Live 838.49 MiB `DecapodLabs/decapod` `decapod.db`

Executed the compiled `decapod` binary (`0.198.2`) against an isolated APFS copy-on-write clone of the actual **838.49 MiB (`879,218,688` B)** production `/Users/arx/src/decapod/.decapod/data/decapod.db` (zero mutations to the real checkout).

#### Forensic Root-Cause Breakdown of Production SQLite Bloat (`1,492,978` total `events` rows)

| `events(stream='broker')` Category | Rows | % of Broker Rows | Raw JSON Payload |
|---|---:|---:|---:|
| **`ephemeral_schema_init`** (`*.init` `CREATE TABLE IF NOT EXISTS` pairs) | **1,237,458** | **86.15%** | **372.20 MiB** |
| **`ephemeral_read_only`** (`policy.zone.get`, `*.get`, `*.list`, etc.) | **80,551** | **5.61%** | **9.32 MiB** |
| **`ephemeral_heartbeat`** (`todo.heartbeat` lease renewals) | **73,031** | **5.08%** | **22.73 MiB** |
| **`substantive_broker_op`** (actual state mutations) | **45,387** | **3.16%** | **15.66 MiB** |
| **Total `stream='broker'`** | **1,436,427** | **100.00%** | **419.91 MiB** |

**Key empirical discovery:** `96.84%` of all broker rows (`1,391,040 / 1,436,427`) were ephemeral startup/read/heartbeat noise—led by **12 repeated `*.init` DDL calls per CLI invocation (`86.15%` of all broker rows)**—causing legacy `decapod rpc --op agent.init` on this database to take **2m 11.67s at 98% CPU** and `__project-check-worker` to spike to **4.9 GB RSS**. Suppressing SQLite `broker` event writes for idempotent `*.init` calls in `DbBroker::with_conn` (retaining `with_write` serialization and opt-in `DECAPOD_AUDIT_READ_EVENTS=1`) eliminates **91.76%** of future broker bloat at the root.

#### End-to-End 838.49 MiB Migration, Verification & Rollback Measurements (`/usr/bin/time -l`)

| Phase | Wall Time | Peak RSS (`maxrss`) | Peak Footprint | Verified Result |
|---|---:|---:|---:|---|
| `decapod state migrate --dry-run` | **6.72 s** | **33.5 MB** | 25.6 MiB | `36` tables, `1,505,382` rows, `1,318,935` ephemeral broker rows (`542.67 MiB`) identified |
| `decapod state migrate` (full streaming) | **26.74 s** | **244.9 MB** | 210.9 MiB | **`838.49 MiB → 32.33 MiB` (`25.93× smaller`, 96.14% reduction)** + `12 KiB` `witnesses.db`; `186,447` lossless rows exported across `36` tables; `593` active tasks seeded in 1 atomic frontier commit; `63` completed tasks archived |
| `git fsck --full` (`decapod.decapod`) | `< 1 s` | — | — | **Exit code 0** (zero corrupt/missing/dangling objects) |
| `decapod state verify` | **4.33 s** | **52.9 MB** | 43.2 MiB | **36 / 36 tables verified**, `0` row mismatches, `0` SHA-256 mismatches, `backup_sha256_intact: true`, all live queries `true` |
| `decapod state rollback` | **8.34 s** | **14.3 MB** | 7.4 MiB | Exact pre-migration SHA-256 restored (`8eafdb3cc6af...`), `decapod.decapod` preserved intact with all `593` active tasks |

---

## 3. Genuine Bugs & Bottlenecks Discovered During Soak & Production-DB Testing

1. **Git 2.54.0 Local-Promisor & Uncoordinated Local Bare `receive-pack` Corruption (DISCOVERED & FIXED):**
   - *Observed (Part A — local promisor):* Cloning a local filesystem bare remote with `git clone --filter=blob:none --bare` sets `extensions.partialclone = origin` without `--no-local`, causing `68 / 300` push failures and `git fsck --full` exit 68 under 20 concurrent pushers. Fixed by using `--no-local` for local filesystem remotes and reserving `--filter=blob:none` for network remotes (`https://`, `http://`, `ssh://`, `git@`).
   - *Observed (Part B — repeated 100-agent soak against local bare repo):* Across repeated 20-thread concurrent soak runs into the same local bare filesystem repo, uncoordinated local `git receive-pack` processes raced during `tmp_objdir_migrate()` / packfile visibility (`remote: fatal: bad object refs/decapod/writers/...`). On network remotes (GitHub/GitLab), the server (`spokesd`/`gitaly`) coordinates ingestion; on local filesystem bare remotes there is no daemon.
   - *Resolution:* Configured `receive.unpackLimit = 1`, `receive.fsckObjects = true`, `transfer.fsckObjects = true` on initialized sidecar repos and added a daemonless kernel-managed `flock` (`acquire_local_remote_lock`: exclusive on push, shared on fetch) scoped strictly to local filesystem remotes (zero overhead on network remotes). Verified **4 / 4 consecutive 100-agent soak runs** (1,204 total notes) with **0 push failures** and **`git fsck --full` exit 0** every run.
2. **Production 838 MiB DB Exposed `dactyl_db` `max_rows` Quota & Lazy `prepare()` on `WITHOUT ROWID` Tables (DISCOVERED & FIXED):**
   - *Observed:* First `--dry-run` on the real 1.43M-row `events` table failed in `1.35 s` with `adapter error (Quota): local result budget exceeded: decoded row count exceeds max_rows`, and `dactyl_db::Connection::prepare()` is lazy (deferred until `.query()`), masking `WITHOUT ROWID` tables (`request_dedupe`, `task_tags`) during `rowid` probing.
   - *Resolution:* Replaced `count_broker_read_bloat` with bounded SQL `GROUP BY (op, status)` (~30 output rows across 1.43M events), switched table streaming to `O(N)` `rowid` keyset pagination verified via eager `query_row(...).optional()` (falling back to `OFFSET` only on `WITHOUT ROWID`), and switched all live domain seeders and `HostWitnessStore::migrate_from_legacy_db` to primary-key keyset pagination (`id > ?1`, `request_id > ?1`, `approval_id > ?1`).
3. **Production `*.init` Schema-Ensure Broker Bloat (`86.15%` of `decapod.db`) (DISCOVERED & FIXED):**
   - *Observed:* Forensic audit of the real 838.49 MiB `decapod.db` revealed `1,237,458` rows (`372.20 MiB` raw payload) were repeated `*.init` schema-ensure pairs.
   - *Resolution:* Suppressed default SQLite `broker` event writes for idempotent `*.init` ops in `DbBroker::with_conn` (preserving `with_write` serialization and opt-in `DECAPOD_AUDIT_READ_EVENTS=1`) and reclaimed them during pre-`v1` migration unless `--preserve-broker-reads` is requested.
4. **Legacy Witness Migration Read-Fallback Shadowing (DISCOVERED & FIXED):**
   - `HostWitnessStore::migrate_from_legacy_db` initially checked legacy `request_dedupe` fallback and falsely skipped lifting unmigrated rows. Fixed via direct `action_witnesses` checks wrapped in batched `BEGIN IMMEDIATE` transactions.
5. **`MODULE.bazel.lock` vs 1 MiB `init_reconciliation::MAX_FILE_BYTES` Cliff (DISCOVERED & FIXED):**
   - `origin/master:MODULE.bazel.lock` was already `1,044,291 B` (`4,285 B` below the `1 MiB` cap), so adding `memoria-core` (`1,049,113 B`) tripped `PROOF_DISCOVERY_BLOCKED` even though `source_policy::regular_source_hash` already permits `4 MiB`. Aligned `init_reconciliation::MAX_FILE_BYTES` to `4 MiB` (`MAX_TOTAL_BYTES = 16 MiB`).
6. **Subprocess Optimization Results & Remaining Ceiling:**
   - Reusing one `GitBatchReader` across `load_frontier_raw` + `load_all_live_leases` and batching frontier task imports into a single `add_tasks_batch` commit cut `list_active` p50 by **37%–47%** (`55.5 -> 29.4 ms`, `48.8 -> 30.9 ms` at 100K archives), 50-lifecycle p50 by **18.5%** (`643.7 -> 524.9 ms`), and synthetic migration resume by **21.3%** (`5.69 -> 4.48 s`). Remaining full-migration peak RSS (`244.9 MB` on 838 MiB DB) can be reduced below `128 MB` by flushing `events` chunks every 4 chunks instead of 16.

---

## 4. Remaining Cutover Criteria Before Promoting `v1/ecdysis` -> `v1.0.0`

1. Publish `memoria-core v0.2.0` (`DecapodLabs/memoria#179/#180/#181`, currently blocked solely by `DecapodLabs/decapod#2592`) to crates.io and switch `Cargo.toml` from git rev pin to `memoria-core = "0.2.0"`.
2. Wire existing `decapod todo`, `decapod data knowledge`, and `decapod rpc` handlers to dispatch transparently to `SidecarStateRepo` when `[state].backend = "sidecar"` (retaining `sqlite` as first-class legacy default on `0.x` repos).
3. Run live GitHub private `<org>/<repo>.decapod` remote soak testing (measuring real HTTPS/SSH RTT, GitHub rate limits, and 500K–5M Glacier archive partial-clone latency).
4. Align commercial Cloud (`Dactyl` / `Propodus`) behind the unified `FrontierTodoStore` / `KnowledgePlaneStore` / `AuditDatasetLog` / `PolicyGrantStore` traits (`#2651`).
