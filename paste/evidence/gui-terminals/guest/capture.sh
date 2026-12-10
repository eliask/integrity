#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
exec uv run --offline --no-project --python /usr/bin/python3 python -I \
    ./record.py output 2>>output/recorder.log
