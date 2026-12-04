# Incremental Python migration: first subsystem

## Scope

This workstream establishes the `enokqa` Python package and `enokqa` CLI, then ports only the deterministic claims/proof health subsystem as its first independently testable slice. It is intentionally not a bulk language conversion. The existing Rust implementation remains the compatibility reference until each replacement has behavioral parity and migration approval.

The Python implementation uses only the standard library. The health store is isolated at an explicit SQLite path (default `.enokqa/health.db`) and does not touch the existing `.decapod/data/decapod.db` canonical state. The evaluator preserves the Old SGT health rules observable in the current implementation: numeric epoch ordering, tied-failure precedence, conservative treatment of unknown/invalid/future evidence, inclusive SLA expiry, exact-ID precedence, and rejection of ambiguous subject aliases. Cache rows are advisory and never input to health evaluation.

## Iteration gate

For this slice, run `scripts/test-python.sh`. Acceptance requires unit tests and a subprocess CLI test for the cases above. Do not remove Rust or TypeScript sources in this iteration. Feature supremacy is a measured, subsystem-by-subsystem comparison against existing contracts, fixtures, and tests, not a declaration based on language choice.

## TypeScript system-estate record

The TypeScript client and Pi extension are migration inputs, not executable targets in the final Python-only design. Their transport, cancellation, caller-isolation, CLI fallback, and host-hook contracts must be inventoried in Markdown before removal. This iteration records that requirement only; it does not claim that TypeScript has been absorbed or that those interfaces have Python parity.

## External design provenance

The phrase “Cipherbot/Grokbot ‘The Old SGT’” is preserved as the user-provided design provenance. No separately supplied Old SGT specification was found in the repository content inspected for this slice, so no additional behavior is attributed to it.
