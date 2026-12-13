# Observed Read-Only Evidence Projection Qualification (`v0.183.0`, `#2239`)

Cross-references: `#2239`, `#1713`, `#1714`, `#1720`, `#1729`, `#1730`, `#2053`, `#2054`, `#2127`, `#2142`, `#2194`, `#2196`, `#2247`, `#2277`.

> **Guardrail:** A view of evidence is not evidence of current applicability; only the canonical kernel evaluation establishes whether recorded evidence applies to the current candidate, target base, policy, custody, and health state.

## Evidence Boundary & Pinned Artifacts

| Artifact | Identity / Version | SHA-256 / Scope |
| --- | --- | --- |
| Released `decapod` binary (`aarch64-apple-darwin`) | `v0.183.0` | `a4f44db83771dcc46c51da0a1a977e23d27ccce06c7a1a1e05fdc73b0a6d0e01` |
| Accepted base commit | `0889e9e3e` (`origin/master`) | `v0.183.0` + PR `#2345` |
| Observation contract | `decapod.observe.v1` | Extended in-place via `decapod.observe-qualification.v1` (zero second projection engine) |
| Canonical read-side allowlist | `ALLOWLISTED_OBSERVE_RPC_OPS` (8 ops) | 1-to-1 aligned with `docs/datastore-v2/logical_contract_v1.json#read_side_observation_operations` |

## Supported Operation & Capability Matrix (`decapod.observe.v1`)

Generated canonically by `decapod::core::observability_projections::build_observation_capability_matrix()`:

| Operation ID | CLI Subcommand | Loopback HTTP Route | Local Profile | Cloud Profile | Pagination / Totals Semantics | Historical Subject Support |
| --- | --- | --- | --- | --- | --- | --- |
| `observe.specs` | `decapod observe specs` | `GET /observe/v1/specs` | Supported (read-only) | Git + governance only (zero SQLite fallback) | `offset`/`limit`, `exact` | Receipt integrity & staleness |
| `observe.timeline` | `decapod observe timeline` | `GET /observe/v1/timeline` | Supported (read-only) | Git + governance only (zero SQLite fallback) | `after_seq` cursor, `exact`/`capped`/`unknown` | Commit & event lineage |
| `observe.workspace` | `decapod observe workspace` | `GET /observe/v1/workspace` | Supported (read-only) | Git + governance only (zero SQLite fallback) | `offset`/`limit`, `exact`/`capped` | Snapshot-bound source anchors |
| `observe.validation_plan` | `decapod observe validation-plan` | `GET /observe/v1/validation-plan` | Supported (read-only) | Git + governance historical & current (zero SQLite fallback) | Bounded rules & historical receipts | Exact immutable `--subject-sha` + current applicability |
| `observe.pr_manifest` | `decapod observe pr-manifest` | `GET /observe/v1/pr-manifest` | Supported (read-only) | Git + governance only (zero SQLite fallback) | Bounded diff (`exact`/`capped`) | Published correspondence & drift |
| `observe.context_provenance` | `decapod observe context-provenance` | `GET /observe/v1/context-provenance` | Supported (read-only) | Git + governance only (zero SQLite fallback) | `offset`/`limit`, `exact`/`capped`/`unknown` | Redacted consultation trace |
| `observe.telemetry` | `decapod observe telemetry` | `GET /observe/v1/telemetry` | Supported (read-only) | Git + governance only (zero SQLite fallback) | `after_seq` cursor, `exact`/`capped`/`unknown` | Bucketed time series |
| `observe.supervisory` | `decapod observe supervisory` | RPC/CLI (`decapod observe supervisory`) | Supported (read-only) | Git + governance only (zero SQLite fallback) | `offset`/`limit`, `exact`/`unknown` | Baseline-relative delta |

### Explicitly Recorded Unsupported Paths

1. `hosted_cloud_datastore_readback_without_dactyl_transport` — When `[repo].backend = "cloud"`, hosted SQL/control tables are not queried locally; projections emit `CLOUD_DATASTORE_READBACK_UNAVAILABLE` and `totals_semantics = "unknown"` instead of falling back to `.decapod/data/decapod.db`.
2. `implicit_cloud_to_local_sqlite_fallback` — Explicitly prohibited; requesting `backend_profile = "local"` on a Cloud repo or `"cloud"` on a Local repo fails closed with `BACKEND_PROFILE_MISMATCH`.
3. `mutating_rpc_or_http_methods_on_observe_surface` — Refused (`403 read_only_enforced` / `405 method_not_allowed`).
4. `schema_versions_other_than_decapod.observe.v1` — Any caller requesting an unsupported `schema_version` / `expected_schema_version` / `X-Decapod-Observe-Version` fails closed with `UNSUPPORTED_SCHEMA_VERSION`.
5. `client_side_or_join_inferred_current_applicability` — Every typed relationship edge sets `join_is_not_authority: true` and `dispositions.view_is_not_current_applicability: true`.
6. `direct_raw_sqlite_or_second_datastore_reads_by_consumers` — Consumers must consume `decapod observe ...`, `decapod rpc --op observe.*`, loopback HTTP `/observe/v1/*`, or the Rust library seam rather than opening raw SQLite files.

## Minimal Versioned Read-Side Consumer Example

### 1. Request (CLI, Process RPC, or Loopback HTTP)

```bash
# CLI: inspect current applicability alongside immutable historical candidate A
decapod observe validation-plan \
  --subject-sha <candidate_a_sha> \
  --backend-profile local \
  --schema-version decapod.observe.v1 \
  --format json

# Process RPC (sessionless, read-only):
decapod rpc --op observe.validation_plan --params '{
  "expected_schema_version": "decapod.observe.v1",
  "backend_profile": "local",
  "subject_sha": "<candidate_a_sha>",
  "expected_repo_id": "<repo_id>",
  "expected_policy_revision": "<epoch_id>"
}'
```

### 2. Fail-Closed Consumer Interpretation Rules

An independently implemented consumer reading a `decapod.observe.v1` JSON payload MUST:

1. Verify `schema_version == "decapod.observe.v1"`, `read_only == true`, and `authoritative == false`.
2. Check `snapshot.consistency.consistent == true` and `coverage.partial_response == false` before treating a response as complete; preserve `coverage.totals_semantics` (`exact` | `capped` | `unknown`), `missing_fields`, `denial_reasons`, and `staleness_reasons`.
3. Key every entity by `ScopedEntityRef.scoped_id` (`"{repo_id}:{entity_kind}:{entity_id}"`) so overlapping IDs across kinds or repositories never collide.
4. Read the 6 separated epistemic dispositions independently — NEVER collapse them:
   - `dispositions.pass_result` (`passed` | `failed` | `partial` | `unrun` | `unknown`)
   - `dispositions.proof` (`currently_applicable_proof` | `historical_proof_only` | `not_proven` | `failed` | `tampered` | `expired`)
   - `dispositions.verified_completion` (`current_candidate_verified` | `historically_verified_on_immutable_subject` | `unverified` | `failed`)
   - `dispositions.approval` (`human_authenticated` | `agent_plan_approved_only` | `pending_human` | `denied` | `absent` | `unknown`)
   - `dispositions.publication` (`accepted_published_corresponds` | `published_drifted` | `superseded` | `not_published` | `unknown`)
   - `dispositions.readiness` (`ready` | `not_ready` | `not_proven` | `stale` | `blocked`)
5. Inspect `applicable_receipt` for current applicability and `historical_receipts[]` for preserved immutable historical verification (e.g., candidate A after `HEAD` moves to B or after task retirement). Treat missing `Option` binding fields (`candidate_head_sha`, `candidate_tree_sha`, `base_commit_sha`, `policy_revision`, `custody_holder`, `grant_ref`) as absent — never default them to `snapshot.worktree.head_commit` and never infer verification from a `"pass"` status string or a `relationship_paths[]` join (`join_is_not_authority == true`).

## Observed Released `v0.183.0` Black-Box Measurements (Disposable Local Repo)

Measured directly against the checksum-verified `v0.183.0` binary (`a4f44db8...6d0e01`) in a fresh disposable Local Git repository:

| Surface | Payload Bytes | Latency | Key Observed Output | Repo Mutation |
| --- | ---: | ---: | --- | --- |
| `decapod observe validation-plan --format json` (Candidate A) | `7,203 B` | `454 ms` | `schema_version = "decapod.observe.v1"`, `authoritative = false`, `overall_readiness = "not_proven"`, `blockers = ["MISSING_ACCEPTANCE_CRITERIA:no_claims_recorded", "MISSING_VALIDATION_RECEIPT"]` | Byte-identical (`0` changes) |
| `decapod observe validation-plan --format json` (Candidate B) | `7,203 B` | bounded | Rebound `candidate_identity.head_commit` to Candidate B SHA; preserved `not_proven` and absent-receipt blockers | Byte-identical (`0` changes) |
| `decapod observe timeline --limit 1 --format json` | `2,025 B` | bounded | Bounded 1-entry envelope with cursor metadata | Byte-identical (`0` changes) |
| `decapod observe pr-manifest --format json` | `2,093 B` | bounded | `correspondence.state = "plan_absent"`, `plan_is_not_published = true` | Byte-identical (`0` changes) |

## Candidate Qualification Coverage (`tests/observability_projections.rs`)

- `issue_2239_candidate_a_historical_proof_preserved_after_head_moves_to_b_and_retirement`: proves candidate A historical proof remains `valid_on_immutable_subject` after `HEAD` advances to B and `task_01` is retired/released, while current applicability for B is `historical_valid_not_currently_applicable` (`overall_readiness = stale`).
- `issue_2239_adversarial_binding_mismatch_matrix_same_sha_and_auth_without_execution`: proves fail-closed refusal for same SHA + wrong policy revision, wrong repo/task/grant, unmet obligation, changed custody, expired health claim, missing evidence ref, unverified success-string-only receipt with empty `git_revision` (never defaulted to `HEAD`), and authenticated human approval without execution (`AUTHORIZATION_WITHOUT_EXECUTION`).
- `issue_2239_version_negotiation_scoped_identities_relationship_paths_and_capability_matrix`: proves `UNSUPPORTED_SCHEMA_VERSION` across library/RPC/HTTP, collision-free `ScopedEntityRef`, bounded `TotalsSemantics` on partial pages, typed `intent -> obligation -> task -> custody -> effect -> proof` + `advisory_context` edges (`join_is_not_authority == true`), and 1-to-1 capability matrix parity with `ALLOWLISTED_OBSERVE_RPC_OPS`.
- `issue_2239_local_and_cloud_profiles_no_implicit_fallback_nonmutating_and_budget`: proves Local & Cloud readback (including historical Git/governance evidence in Cloud mode with zero SQLite fallback even when a local `decapod.db` exists), `BACKEND_PROFILE_MISMATCH` denial, byte-identical non-mutation of `.decapod/data/decapod.db` and `.decapod/governance.json`, and bounded payload/latency checks.
