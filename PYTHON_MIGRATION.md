# Python package and first health subsystem slice

The new Python package is `enokqa` under `python/enokqa/`, installed with `pip install .` and exposed as the `enokqa` command. The first command family is `enokqa health`: initialize an isolated store, record a claim, append a proof observation, derive health, and list derived health. JSON is the stable machine-readable output for this slice.

This is the first step of a staged Rust-to-Python migration. It does not remove Rust or TypeScript. Existing Rust remains authoritative for all unmigrated behavior, and the Python health database intentionally uses `.enokqa/health.db` rather than writing into Decapod's canonical datastore. See [the migration design](docs/architecture/python-migration.md).

Quick local check:

```bash
./scripts/test-python.sh
python -m pip install .
enokqa health --help
```
