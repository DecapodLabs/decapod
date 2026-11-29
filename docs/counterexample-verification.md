# Bounded Executable Counterexample Verification (`#2010`)

Cross-references: `#2010`, `#1762`, `#1796`, `#1982`, `#1070`, `#1964`, `#1935`.

## Purpose & Authority Boundary

`src/decapod/core/counterexample.rs` defines Decapod's versioned (`1.0.0`) optional producer/consumer contract for bounded executable counterexamples against explicitly accepted behavior requirements.

- **Evidence proposals, never self-authorizing authority:** A local agent, read-only reviewer, or independent permitted verifier may propose a bounded counterexample artifact (`CounterexampleArtifact`). Independent observed execution and Decapod's existing admission policy determine completion readiness.
- **No new runtime, daemon, database, or cloud dependency:** Counterexample evaluation reuses `src/decapod/core/bounded_process.rs`, `ring::signature::ED25519`, and `src/decapod/core/validation_runtime.rs` (`ValidationReport::apply_counterexample_evaluations`).
- **Proof plan preservation:** Applying counterexample evaluations never removes or weakens existing `stage_dispositions` or required proof obligations; diagnostic output remains strictly informational (`PolicyEnforcementMode::Informational`) unless requiredness is explicitly established by current accepted project policy (`PolicyEnforcementMode::RequiredByAcceptedPolicy`).

## Classification Taxonomy

The kernel and any independent consumer (`independent_consume_counterexample_json`) independently derive `CounterexampleResultClass` and never promote unverified producer claims:

| Class | Meaning | Can block required readiness? |
| --- | --- | --- |
| `confirmed_regression` | Trustworthy contained execution against a sound oracle (`AcceptedRequirement`, `IndependentInvariant`, or `FiniteSoundReferenceOracle`) violated the requirement on the exact candidate and complied on the clean accepted base (where meaningful). | Yes, only when bound to the exact candidate/base/policy/lease and required by accepted policy. |
| `preexisting` | Both accepted base and candidate violate the requirement. | No (informational / tracked separately). |
| `invalid_reproducer` | Invalid syntax, missing dependency, mismatched requirement oracle, `UntrustedGeneratedOracle`, or `GuessedExpectedAnswer`. | No. |
| `inconclusive` | Timeout, cancelled run, truncated output, or missing meaningful base comparison. | No. |
| `environment_dependent` | Environment skew or base/candidate `environment_digest` mismatch. | No. |
| `unverified_hypothesis` | Uncontained runner (`PosixLimitsOnly`, `UncontainedHostProcess`, `UntrustedSelfReported`), `unsupported/not_run` containment, or candidate satisfied the requirement. | No. |

## Containment & Honest Disclosure Boundaries

- Untrusted generated code requires measured independent sandbox/VM/container isolation (`ContainmentMeasurement::Supported` with `no_unexpected_egress`, `read_write_scope_enforced`, positive CPU/wall/memory/output quotas, and verified descendant cleanup).
- **POSIX rlimits alone are not filesystem or network isolation.** `evaluate_containment_support` and `run_bounded_counterexample_command` refuse to spawn untrusted code under `ExecutorTrustClass::PosixLimitsOnly` or `UncontainedHostProcess` and report `unsupported/not_run` honestly.
- **Out-of-band bypasses:** `report_out_of_band_bypass` discloses simulated or observed bypasses outside Decapod (`observed_outside_decapod: true`, `prevented_by_kernel: false`) rather than falsely claiming Decapod prevented host/VCS actions outside its control plane.

## Bounded Differential Fuzzing & SARIF 2.1.0 Output

- `run_bounded_differential_fuzz` runs deterministic seeded property/differential fuzzing (capped at `MAX_FUZZ_TRIALS = 10_000`) against a finite sound reference oracle and shrinks counterexamples to a minimal reproducible input and seed. Generated proposals cannot replace accepted checks or select the oracle.
- `to_sarif_log` emits offline, bounded SARIF `2.1.0` JSON (`MAX_FINDINGS_OUTPUT = 128`) carrying `result_class`, `claimed_result`, `binding_valid`, `blocks_readiness`, `informational_only`, `candidate_commit`, `accepted_base_commit`, `trace_digest`, and `containment_status`.

## RPC Consumer Surface

- `decapod rpc --op counterexample.evaluate` (read-only, sessionless, allowed in both Local and Cloud repositories) accepts `artifact` (`CounterexampleArtifact`), `expected` (`ExpectedCounterexampleContext`), optional `policy_mode` (default `informational`), and optional `include_sarif` (`bool`).
- It returns the kernel-evaluated `CounterexampleEvaluation`, derived `blockers`, optional offline SARIF `2.1.0` log, and `authorizes_publication: false`. Its classification and binding checks match `independent_consume_counterexample_json`.

## Open Acceptance Item (`#2010` #5)

Negative-first acceptance items `#1` through `#4` and the `counterexample.evaluate` CLI/RPC consumer contract are verified by `tests/counterexample_admission_2010.rs`. Acceptance item `#5` (held-out repository task benchmark comparing outcomes, false alarms, latency, tokens, and repair cost with/without optional counterexample production before shipping any optional producer integration) remains **OPEN** and tracks keeping `#2010` open post-merge.
