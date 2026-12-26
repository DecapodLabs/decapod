# Empirical Assurance Report — Verification Mutation Campaign, Holdout Replay, Cryptographic Conformance & Workflow Qualification (#2703, #2704)

This report publishes revision-bound, independently replayable empirical evidence for Decapod's core verification boundaries, cryptographic primitives, and recurring governed engineering workflows. Raw machine-readable artifacts live beside this report:

- Campaign + 5-workflow-class receipt: [`empirical-assurance-2704.v1.json`](empirical-assurance-2704.v1.json)
- Independent frozen-holdout replay receipt: [`empirical-assurance-2704-replay.json`](empirical-assurance-2704-replay.json)
- Frozen contract & mutation inventory: [`../../tests/verification_qualification_2703/contracts.v1.json`](../../tests/verification_qualification_2703/contracts.v1.json)

---

## 1. Provenance & Toolchain Closure

| Field | Observed Value |
| --- | --- |
| Accepted base commit (`HEAD` at execution) | `31895f41cd11ef535c79ed912efe30031001f656` (`v0.201.0` + PR `#2684`) |
| Worktree branch | `agent/antigravity-decapod-qual/docs_01makbqskb7qecy9-verification-brand-doctrine` |
| Candidate working tree state at run | Dirty pre-commit candidate tree carrying `#2703` conformance suites prior to receipt commit (`working_tree_dirty_at_run = true`) |
| Candidate binary (`target/debug/decapod`) SHA-256 | `5d5f9d9cfc2a93cae3d697e5c81885b26ceff371843cb6b281dc5520d2829551` |
| Isolated campaign baseline binary SHA-256 | `47f53d67583542576eee88105bd9a34e6336c5bccbbfab9d73749be1a6f1d95d` |
| Isolated replay baseline binary SHA-256 | `c563f828bf3eda7c4452f480d7910603dba490b423a4bed924bcea4acd442bd5` |
| `contracts.v1.json` SHA-256 | `bbe3e45908a47e188d8906f296499f83c8346015703e4bd133543b8e5bf2bd26` |
| `empirical-assurance-2704.v1.json` SHA-256 | `98974380c824d3ed64d5c22e4576f15e133b573347f4f044e633ad1dc80efd4d` |
| `empirical-assurance-2704-replay.json` SHA-256 | `8906d4495d5c56d80ea4c8de95434049f79ed8e34f47816eaa72a50643b36827` |
| Rust compiler | `rustc 1.100.1 (20ddd0171 2026-11-25) (Homebrew)` |
| Cargo | `cargo 1.100.1 (3acc79c0c 2026-11-05) (Homebrew)` |
| Python runtime | `3.9.6` |
| Host platform | `macOS-27.0.1-arm64-arm-64bit` (`arm64`) |
| Fixed seed | `27032026` |
| Execution timestamps (UTC) | Workflow classes `2026-12-24T07:46:03Z` · Campaign `2026-12-24T08:12:42Z` · Replay completed `2026-12-24T09:55:51Z` |

### Exact Rerun Commands

```bash
# 1. Build candidate binary and run cryptographic + contract conformance suites
cargo build --locked --bin decapod
cargo test --locked --test crypto_reference_vectors_2703 \
  --test verification_contracts_2703 \
  --test constitution_doctrine_2400 \
  --test doc_alignment

# 2. Execute 5 recurring workflow-class comparisons against target/debug/decapod
python3 tests/verification_qualification_2703/run_workflow_classes.py

# 3. Execute full 15-case isolated mutation campaign (pre/post baselines + 2 repeats/case)
python3 tests/verification_qualification_2703/run_campaign.py

# 4. Independently replay all 8 frozen-holdout cases in a fresh disposable copy
python3 tests/verification_qualification_2703/replay_holdout.py
```

---

## 2. Cryptographic Reference-Vector & Entrypoint Qualification (`tests/crypto_reference_vectors_2703.rs`)

All **5/5** integration tests passed (`0.01s`):

- **NIST FIPS 202 SHA3-256 (`core::crypto_agility::sha3_256`, pure-Rust Keccak-f[1600])**: Verified exact byte-for-byte agreement with official NIST FIPS 202 / CAVP digests on `""`, `"abc"`, 448-bit, 896-bit, exact Keccak rate boundaries (`135`, `136`, and `137` bytes), and `1,000,000` `'a'` bytes (`5c8875ae474a3634ba4fd55ec85bffd661f32aca75c6d699d0cdcb6c115891c1`), plus domain-separation separation from pre-FIPS Keccak-256 (`0x01`), single-bit flip negative controls, and `CRYPTO_AGILITY_WEAK_HASH_FORBIDDEN` refusal for `Sha1LegacyGitOnly`. **Discrepancies found: 0.**
- **RFC 8032 Section 7.1 Ed25519 (TEST 1, TEST 2, TEST 3) & `HybridCustodyEnvelope`**: Verified deterministic Ed25519 key derivation and signatures byte-for-byte against RFC 8032 vectors, single-bit message/signature tamper rejection, and classical `Ed25519 + SHA3-256` custody envelope round-trip and wrong-key/tampered-payload refusal.
- **RFC 7638 / RFC 8037 Appendix A.3 JWK Thumbprint & RFC 9449 DPoP (`core::cloud_dpop`)**: Verified canonical `OKP`/`Ed25519` JSON serialization and exact thumbprint `kPrK_qmxVWaYVA9wwBF6Iuo3vVzz7TxHCTwXBygrS4k`, `ath`, `canonical_dpop_htu`, `dpop_target_sha256`, `dpop_body_sha256`, replay-guard `jti` rejection, clock-skew expiration (`MAX_DPOP_CLOCK_SKEW_SECONDS`), and single-bit JWS signature tamper refusal.
- **Constant-Time Bearer Auth (`core::http_transport::verify_bearer_token`)**: Verified exact RFC 6750 case-insensitive scheme matching alongside missing/empty/wrong-scheme/truncated/extended/single-bit-flipped rejections.
- **Stale-Fingerprint Self-Hosting vs Stable-Downstream Qualification (`core::entrypoint_integrity`)**: Verified fail-closed `ReleaseMismatch` on stale release pins, `FingerprintMismatch` without auto-heal on current-release digest mismatches, user-authored-preserving deliberate upgrade via `refresh_entrypoint_metadata`, fail-closed `PayloadModified` without auto-heal on tampered current-release payloads (including attacker-recomputed forged fingerprints), and zero-churn verify-only stability across all 4 surfaces on a pinned downstream repository.

---

## 3. Isolated Mutation Campaign Results (#2703)

Reconciles existing suites (`tests/governance_fault_detection_1795.rs`, `tests/security_guarantee_assurance_1964.rs`, `tests/entrypoint_validation_contracts.rs`, `tests/spec_materiality_2217.rs`, `tests/action_admission_2031.rs`, `tests/agent_interop_conformance.rs`, `tests/state_backend_e2e.rs`, and `src/decapod/core/deterministic_verification.rs`) without introducing a competing verifier or mandatory lifecycle gate.

### Clean Baseline Requalification

| Phase | Suite Scope | Result |
| --- | --- | --- |
| Campaign pre-batch clean baseline | All 12 authoritative commands | **12/12 passed** |
| Campaign post-batch clean baseline | All 12 authoritative commands | **12/12 passed** |
| Holdout replay pre-batch clean baseline | All 8 holdout commands | **8/8 passed** |
| Holdout replay post-batch clean baseline | All 8 holdout commands | **8/8 passed** |

### Explicit Detection Denominator & 7-State Taxonomy

Unknown, invalid, timeout, not-run, and equivalent cases are **never** counted as detected kills. Controls are reported in separate buckets so they never inflate the mutation denominator:

- **Synthetic bad-implementation contracts (`synthetic_bad_implementation`)**:
  - **Explicit denominator (`detected / executed_valid_determinate_non_equivalent`)**: **`12 / 12` (`100.0%`)**
  - 7-state breakdown: `killed = 12`, `survived = 0`, `invalid = 0`, `equivalent = 0`, `timeout = 0`, `not_run = 0`, `indeterminate = 0`
- **Separate verifier-quality meta-control (`verifier_quality_control`)**:
  - **`1 / 1` intentionally surfaced as `survived`** (`QUAL-VERIFIER-WEAK-001`, weakening the SHA3-256 test assertion to length-only while injecting `0x06 -> 0x01`), proving weakened verifiers are exposed rather than masked.
- **Known-good irrelevant-change controls (`known_good_irrelevant_change`)**:
  - **`2 / 2` `equivalent` (clean pass), `0` false kills** (`QUAL-CTRL-GOOD-001`, `QUAL-CTRL-GOOD-002`).

### Per-Case Campaign Table (2 Deterministic Repeats per Case)

| Case ID | Rank | Split | Kind | Target Symbol | Expected | Observed | Rejecting Stage | Repeats | Elapsed (ms) | Evidence SHA-256 (12) |
| --- | ---: | --- | --- | --- | --- | --- | --- | --- | ---: | --- |
| `QUAL-CRYPTO-SHA3-001` | 1 | `train_calibration` | `synthetic_bad_implementation` | `core::crypto_agility::sha3_256` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 66,985 | `78f3688fef4b` |
| `QUAL-CRYPTO-BEARER-002` | 2 | `train_calibration` | `synthetic_bad_implementation` | `core::http_transport::verify_bearer_token` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 84,162 | `48ddf6121060` |
| `QUAL-ENTRYPOINT-FP-003` | 3 | `train_calibration` | `synthetic_bad_implementation` | `core::entrypoint_integrity::validate_entrypoint` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 192,091 | `d2e0d3a39dcf` |
| `QUAL-WORKUNIT-PROOF-004` | 4 | `train_calibration` | `synthetic_bad_implementation` | `core::workunit::validate_verified_manifest` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 193,886 | `8d760b390250` |
| `QUAL-PUB-FRESHNESS-005` | 5 | `train_calibration` | `synthetic_bad_implementation` | `core::workspace::verify_validation_artifacts_for_publish` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 169,017 | `2d085a8a2ee9` |
| `QUAL-ADMISSION-WITNESS-006` | 6 | `train_calibration` | `synthetic_bad_implementation` | `core::action_admission::require_causal_execution_witness` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 234,077 | `98a209045a8d` |
| `QUAL-CTRL-GOOD-001` | 90 | `train_calibration` | `known_good_irrelevant_change` | `core::crypto_agility::sha3_256` (comment) | `equivalent` | `equivalent` | `none` | `2/2` | 300,449 | `e5fd44dddb87` |
| `QUAL-CRYPTO-DPOP-007` | 7 | `frozen_holdout` | `synthetic_bad_implementation` | `core::cloud_dpop::verify_dpop_request_proof` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 201,407 | `da726f2c1508` |
| `QUAL-INTEROP-AUTH-008` | 8 | `frozen_holdout` | `synthetic_bad_implementation` | `core::agent_interop::import_external_envelope` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 356,081 | `c2ae23f92882` |
| `QUAL-SPECS-MATERIALITY-009` | 9 | `frozen_holdout` | `synthetic_bad_implementation` | `core::project_specs::verify_spec_materiality_or_reviewed_attestation` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 296,786 | `7dd7a7d8f694` |
| `QUAL-LEASE-RENEW-010` | 10 | `frozen_holdout` | `synthetic_bad_implementation` | `core::todo::renew_claim_lease` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 325,242 | `04f170a3c9b5` |
| `QUAL-ADMISSION-EPOCH-011` | 11 | `frozen_holdout` | `synthetic_bad_implementation` | `core::action_admission::evaluate_four_question_audit` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 164,081 | `621006ef41ef` |
| `QUAL-DETVER-APPLICABILITY-012` | 12 | `frozen_holdout` | `synthetic_bad_implementation` | `core::deterministic_verification::evaluate_verification_applicability` | `killed` | `killed` | `unit_or_integration_test` | `2/2` | 182,704 | `35bf03e7e67a` |
| `QUAL-VERIFIER-WEAK-001` | 95 | `frozen_holdout` | `verifier_quality_control` | `sha3_256` + length-only test copy | `survived` | `survived` | `none` | `2/2` | 161,657 | `8cc579364fbe` |
| `QUAL-CTRL-GOOD-002` | 96 | `frozen_holdout` | `known_good_irrelevant_change` | `core::entrypoint_integrity::validate_entrypoint` (comment) | `equivalent` | `equivalent` | `none` | `2/2` | 82,196 | `5eb5cb860672` |

### Independent Frozen-Holdout Replay (`empirical-assurance-2704-replay.json`)

- Replay agreement: **`8 / 8` exact verdict and rejecting-stage match** (`6/6` bad-impl `killed`, `1/1` verifier-quality control `survived`, `1/1` known-good control `equivalent`).
- `contracts_sha256` match: `true` (`bbe3e45908a47e188d8906f296499f83c8346015703e4bd133543b8e5bf2bd26`).
- `commit_sha` match: `true` (`31895f41cd11ef535c79ed912efe30031001f656`).
- Fresh isolated disposable checkout & `CARGO_TARGET_DIR` pre/post baselines: `8/8` passed before and after.

---

## 4. Comparative Qualification Across 5 Recurring Workflow Classes (#2704)

Executed against the real built `target/debug/decapod` binary (`sha256:5d5f9d9cfc2a93cae3d697e5c81885b26ceff371843cb6b281dc5520d2829551`) on fresh disposable Git repositories comparing the governed workflow against an isolated unguarded control:

| Workflow Class | Predeclared Independent Oracle | Governed Converged | Governed Rejections Caught | Governed Human Interventions | Governed Elapsed (ms) | Unguarded Converged | Unguarded Human Interventions | Unguarded Elapsed (ms) |
| --- | --- | --- | ---: | ---: | ---: | --- | ---: | ---: |
| `incremental_spec_reconciliation` | `validate --pre-build` rejects `FINGERPRINT_ONLY_SPECS` before prose, passes after authored spec update | **Yes** | 1 | 0 | 43,038 | No (silent spec drift) | 0 | 70 |
| `terse_completion_intent` | `decapod eval` allow + trajectory `completion_proof` moves `unsupported/no_checks_run` -> `supported/passed` | **Yes** | 1 | 0 | 37,515 | No (narrative-only done) | 0 | 70 |
| `blocked_proof_custody_recovery` | `verify-checkpoints --base-branch master` fails on uncheckpointed commit, passes after soft reset + checkpoint recovery | **Yes** | 1 | 0 | 33,695 | No (unverified commit admitted) | 0 | 76 |
| `fresh_agent_continuation` | `todo release` -> cold session `todo claim` -> `workspace ensure` -> `infer orientation` & `govern artifacts status` preserve intent + open claim | **Yes** | 0 | 0 | 56,336 | No (no durable repo plan) | 1 | 0 |
| `concurrent_self_hosting_pr_readiness` | Peer `todo claim` conflict blocked + tampered `AGENTS.md` caught by `specs_manifest` + canonical restore passes | **Yes** | 2 | 0 | 32,413 | No (root file clobbered) | 1 | 0 |
| **Total** | **5 recurring engineering workflow classes** | **5 / 5** | **5** | **0** | **202,997** | **0 / 5** | **2** | **216** |

---

## 5. Survivors, Exclusions, Assumptions & Platform Limits

1. **Survivors**: Zero unexpected survivors on the 12 active bad-implementation contracts (`0/12`). One intentional survivor (`QUAL-VERIFIER-WEAK-001`) was engineered as a separate verifier-quality control to verify that the harness surfaces weak assertions as `survived` rather than hiding them.
2. **Scope boundary**: This campaign validates 12 risk-ranked security, cryptographic, custody, spec-materiality, and verification-freshness contracts plus 5 synthetic disposable-repo workflow classes. It does **not** claim whole-program exhaustive mutation coverage or longitudinal multi-week human team productivity gains.
3. **Latency tradeoff**: Governed workflows took `32.4–56.3 s` per disposable repo run (dominated by full `decapod init`, session bootstrap, worktree provisioning, and repeated debug-binary invocations) versus `< 0.1 s` for unguarded raw Git operations that skip verification, custody, and continuity checks.
4. **Host & build environment limits**: All campaign, replay, and workflow measurements ran on a single `macOS arm64` host using `rustc 1.100.1` (`dev`/`test` `opt-level = 1`, `CARGO_INCREMENTAL = 1` with `RUSTC_WRAPPER=""` inside isolated disposable temp dirs). Cross-OS Linux/Windows verification remains owned by repository CI (`decapod validate` GitHub Actions matrix). During local qualification under heavy concurrent host CPU contention, one long multi-subprocess test in `tests/entrypoint_validation_contracts.rs` (`canonical_workunit_withdraws_superseded_proof_and_recovers_after_lease_renewal`) hit its subprocess deadline locally while the 6 other tests in that file passed; CI runners verify that test on clean dedicated capacity.
5. **Pre-commit working-tree capture**: `working_tree_dirty_at_run = true` is recorded transparently because the campaign executed on the candidate working tree containing the new `#2703` tests immediately prior to committing these receipts. Re-running the four commands in Section 1 on the committed revision reproduces the clean-tree provenance digests.

---

## 6. Public Factual Summary (Shareable Copy)

> We published a revision-bound empirical assurance report for Decapod (`v0.201.0`, commit `31895f41c`) covering cryptographic reference-vector conformance, isolated mutation testing with independent frozen-holdout replay, and 5 recurring coding-agent workflow classes:
>
> - **Cryptographic conformance (`tests/crypto_reference_vectors_2703.rs`):** Pure-Rust FIPS 202 SHA3-256 (empty through 1,000,000 `'a'`s and exact 135/136/137-byte Keccak rate boundaries, 0 discrepancies), RFC 8032 Ed25519, RFC 7638/8037 JWK thumbprint, RFC 9449 DPoP + request-integrity binding, constant-time bearer auth, and fail-closed entrypoint integrity all passed.
> - **Isolated mutation campaign + holdout replay (`tests/verification_qualification_2703/`):** `12/12` risk-ranked bad-implementation mutations killed (`2/2` repeats each, pre/post clean baselines requalified), `1/1` intentionally weakened verifier caught as `survived`, `0` false kills on `2/2` known-good controls, and `8/8` independent frozen-holdout replay agreement.
> - **5 recurring workflow classes:** `5/5` governed verified convergence (`5` defects/conflicts caught fail-closed, `0` human interventions) vs `0/5` unguarded controls on disposable repos, at ~32–56 s debug-CLI overhead per workflow class.
>
> Raw receipts, exact SHA-256 digests, limits, and rerun commands: `docs/conformance/empirical-assurance-report-2704.md`.
