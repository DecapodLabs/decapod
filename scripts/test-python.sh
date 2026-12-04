#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
PYTHON_BIN="${PYTHON:-python3}"
"$PYTHON_BIN" -m unittest discover -s tests/python -v
"$PYTHON_BIN" -m enokqa --help >/dev/null
