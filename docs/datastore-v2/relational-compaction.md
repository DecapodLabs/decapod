# Compact relational storage: verified first cut

Status: incremental, candidate source only; full governance validation, published binaries,
and hosted cloud service proof are **not** implied by this document.

## Design boundary

Decapod owns the canonical **logical** model: task/custody transitions, immutable
events, authoring/verification/obligation bindings, knowledge and operator input.
Local SQLite is one repository-scoped file, so it needs no repeated tenant ID.
The hosted cloud service uses a shared PostgreSQL backend, so its physical layout
binds every authoritative row to a server-derived repository scope. Dactyl owns
physical execution, never authority or schema policy.

Physical DDL cannot be byte-identical across a single-repo SQLite file and a
multi-tenant Supabase database without adding waste to local mode. Parity means
identical domain data, constraints, transition semantics, and proof, with
explicitly classified cloud-only identity/billing/entitlement tables.

## Increment: five redundant SQLite indexes

The following historical nonunique btrees duplicate an existing SQLite UNIQUE
btree's leftmost search key:

| Remove | Authoritative replacement |
| --- | --- |
| `idx_categories_name(name)` | `categories UNIQUE(name)` |
| `idx_risk_zones_name(zone_name)` | `risk_zones UNIQUE(zone_name)` |
| `idx_task_owners_task(task_id)` | `idx_task_owners_task_agent UNIQUE(task_id,agent_id)` |
| `idx_task_dependencies_task(task_id)` | `task_dependencies UNIQUE(task_id,depends_on_task_id)` |
| `idx_preferences_category(category)` | `preferences UNIQUE(category,key)` |

A new migration removes each obsolete btree only after checking that its exact
definition is nonunique, nonpartial, ascending/BINARY and matches the intended
key, and that an ascending/BINARY full UNIQUE replacement exists in the same
table. The entire operation runs under `BEGIN IMMEDIATE`, rolls back on
unrecognized definitions, and never modifies any row. New initialization paths
do not recreate the obsolete trees. Reverse-lookup indexes and
`idx_preferences_key` remain: their access paths are not supplied by the
leftmost prefix.

DROP frees pages for reuse. It does not guarantee a smaller existing SQLite
file until a separately governed maintenance operation rebuilds it. No VACUUM,
WAL, synchronous, journal, row format, proof hash, or compaction schedule change
is part of this increment. Savings and runtime speedups remain unmeasured until
the dedicated benchmark is executed.

## Hosted cloud boundary

Hosted physical layout, multi-tenant repository keying, and server-side
PostgreSQL migrations are governed independently by the hosted service behind
its versioned client/RPC interface. Local SQLite does not copy auth sessions,
entitlements, or repeated tenant metadata; cross-backend parity is defined at
the logical interface contract (domain data, constraints, transition semantics,
and proof) rather than physical DDL identity.

## Local identity context (one row, no hot-row tenant strings)

A repository-local SQLite file now has a single `repository_scope` row with
a stable repository identity, optional GitHub owner/repository observation,
an observed OS user and explicit unresolved organization identity. The
integer singleton key is the rowid; there is no second index. New and
migrated stores seed the record once. Reinitialization, Git remote changes,
and repeated migrations do not rewrite this binding.

The observed Git remote cannot prove whether the owner is a person or an
organization. Local OS identity is likewise observational and cannot
authorize cloud data access. The hosted service must resolve real principals,
organization relationships and repository keys from authenticated sessions
and grants. This design deliberately avoids storing human-readable tenant
names on every local event/task/proof row while retaining explicit identity
context for offline production work.
