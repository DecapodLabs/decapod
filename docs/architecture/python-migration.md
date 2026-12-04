# Incremental Python migration: first subsystem

## Scope

This workstream establishes the `enokqa` Python package and `enokqa` CLI, then ports only the deterministic claims/proof health subsystem as its first independently testable slice. It is intentionally not a bulk language conversion. Existing Rust remains the compatibility reference until each replacement has behavioral parity and migration approval.

The Python implementation uses only the standard library. The health store is isolated at an explicit SQLite path (default `.enokqa/health.db`) and does not touch Decapod's canonical state. Cache rows are advisory and never input to evaluation.

## Iteration gate

Run `scripts/test-python.sh`. Acceptance requires unit tests and a subprocess CLI test for the cases above. Do not remove Rust or TypeScript sources in this iteration.

## TypeScript system-estate record

TypeScript interfaces are migration inputs, not executable targets in this slice. Their contracts must be inventoried in Markdown before removal. This iteration does not claim TypeScript absorption or Python transport parity.
