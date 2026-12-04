#!/usr/bin/env python3
"""Allow `python -m enokqa` to run the supported CLI."""
from .cli import main

raise SystemExit(main())
