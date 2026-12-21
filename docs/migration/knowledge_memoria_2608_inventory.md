# Decapod Repository Knowledge -> Memoria Compatibility Inventory & Gap Assessment (`#2608`)

**Schema Version:** `decapod.knowledge-memoria-migration.v1`
**Primary Legacy Module:** `src/decapod/plugins/knowledge.rs`
**Embedded Bridge Module:** `src/decapod/plugins/memoria_bridge.rs`

## 1. Architectural Boundary

Decapod retains ownership of governance, intent, custody, proof gates, publication readiness, todo/lease state, and unrelated SQLite tables (`decapod.db` non-knowledge tables, `todo.db`, `automation.db`, `federation`, `sessions`).

Only repository-scoped knowledge persistence is migrated behind existing Decapod entry points (`decapod data knowledge`, `store.upsert`/`store.query`, `context.resolve`, `govern capsule query`).

- **Acyclic dependency boundary:** `memoria_bridge` implements the 256-byte Memoria core datagram wire contract (`MEMO`, v1, SHA-256 checksummed) plus SHA-256-verified auxiliary attachment records directly inside Decapod with zero dependency on any sibling filesystem checkout. Once a pinned crates.io `memoria-core` release is published, the inner storage engine can be swapped without changing Decapod's public contracts.
- **Repository & worktree isolation:** `canonical_repo_identity` binds all Git worktrees of the same repository to one canonical `repo_id` while isolating forks and rejecting ambient personal store paths (`~/.memoria`).
- **Legacy SQLite recoverability:** Legacy SQLite `knowledge` writes remain intact and recoverable until shadow-read parity, rollback rehearsal, and integrated scale evidence pass.

## 2. Inventory of Direct SQL Surfaces, Transactions, Projections & Backups

| Category | Surfaces |
| --- | --- |
| Legacy SQLite Tables | `decapod.db:knowledge`, `decapod.db:events` (`stream = 'knowledge'`), pre-consolidation `knowledge.db` (migration input only) |
| Direct SQL Readers/Writers | `src/decapod/plugins/knowledge.rs`, `src/decapod/core/migration.rs`, `src/decapod/core/schemas.rs` |
| Transaction Boundaries | `DbBroker::with_transaction(knowledge.add)`, `DbBroker::with_conn(knowledge.decay)`, `DbBroker::with_transaction(knowledge.decision_revoked)`, snapshot reads (`get`/`search`/`resolve_context`/`resolve_applicable_lessons`) |
| Projections | `KnowledgeContext`, `LessonRetrievalResult`, `KnowledgeFeedbackSummary`, `ExplicitItemFeedbackSummary`, `DeterministicContextCapsule.knowledge`, `ContextBundle` |
| Backups & Recovery | Content-addressed `LegacyKnowledgeSnapshot`, append-only 256-byte datagram log + SHA-256 aux log, `recover_partial_tail`, `rollback_to_legacy_sqlite` |
| Agent-Facing Contracts | `decapod data knowledge add|search|show|promote`, `decapod rpc --op store.upsert|store.query`, `decapod rpc --op context.resolve`, `decapod govern capsule query` |

## 3. Issue-to-Parity Mapping (`#657`, `#2023`, `#2040`, `#2045`, `#2051`, `#2401`, `#2493`, `#2557`)

| Issue | Required Semantics | Memoria Wire / Aux Mapping | Gap Assessment |
| --- | --- | --- | --- |
| `#657` | Write-time source attestation, explicit supersession, secret rejection, promotion firewall | `AuxEntryPayload` + `AuxEventPayload` (`knowledge.write_attestation`, `knowledge.before_correction`, promotion events) | Closed via lossless aux attachment records linked by SHA-256 from 256-byte datagram |
| `#2023` | Epistemic claim boundaries, non-authoritative retrieval, evidence provenance | `claim_id`, `provenance`, `FLAG_PROCEDURAL`, non-authority preservation | Closed; retrieval text remains data, never policy |
| `#2040` | Scoped applicability, merge/supersede/reject conflict policy, conditional CAS (`expected_supersedes_id`) | Exclusive `fs2` writer lock + generation CAS guard | Closed; version skew rejected deterministically |
| `#2045` | Bounded ambient context resolution without new routine commands | Shadow-read comparator + `ambient_learning::resolve_ambient_context` | Closed; zero new routine commands required |
| `#2051` | Separated temporal facets, lineage refs, authorized decision revocation | `DatagramKind::Revocation`, `FLAG_REVOKED`, `AuxPayload::Revocation` | Closed; revocations preserved across cutover and rollback |
| `#2401` | Structured engineering lessons & verification recipes, guarded promotion | Lossless `AuxEntryPayload` preserving `LESSON_CONTENT_MARKER` + JSON recipe | Closed; arbitrary long lesson bodies round-trip outside 256-byte header |
| `#2493` | Explicit per-item vs unattributed feedback, path-boundary scopes, pre-truncation conflict detection | Full event replay + shadow-read query/lesson comparator | Closed; equivalence verified before cutover |
| `#2557` | Cross-session durability, cold continuation, non-resurrection of revoked/superseded entries | Append-only datagram log + rollback tombstone enforcement | Closed; `rollback_to_legacy_sqlite` enforces `resurrected_revoked_entries == 0` |

## 4. Stage Transitions & Atomicity Contract

1. `LegacySqliteAuthoritative`: SQLite is the sole authoritative writer.
2. `SnapshotTaken` / `ShadowReadActive`: `snapshot_legacy_sqlite` + `migrate_idempotent` populate Memoria idempotently while SQLite remains the sole authoritative writer; `shadow_read_compare` verifies exact equivalence.
3. `MemoriaAuthoritative`: `cutover_to_memoria` switches authoritative writer to Memoria **only** when `ShadowReadDiffReport.equivalent == true`.
4. `RolledBackToLegacy`: `rollback_to_legacy_sqlite` reconciles all post-cutover writes back to SQLite in one `DbBroker` transaction while enforcing all revocations/supersessions so no revoked entry is ever resurrected.
