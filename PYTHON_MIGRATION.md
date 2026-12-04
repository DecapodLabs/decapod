# Python package and first health subsystem slice

The new Python package is `enokqa` under `python/enokqa/`, installed with `pip install .` and exposed as the `enokqa` command. The first command family is `enokqa health`: initialize an isolated store, record a claim, append a proof observation, derive health, and list derived health.

This is the first step of a staged migration. It does not remove Rust or TypeScript. Existing Rust remains authoritative for unmigrated behavior.

```bash
./scripts/test-python.sh
python -m pip install .
enokqa health --help
```
