#!/usr/bin/env bash
# Runs inside the VM: 20 valid trials per cell and build for every experiment, then summary.
# The paste experiments, whose writes are milliseconds apart, run two shells at a time.
set -euo pipefail
work=$(cd -- "${1:-$HOME/zwp}" && pwd)
rm -rf -- "$work/results" "$work/summary.jsonl"
trials() { uv run --offline --no-project --python /usr/bin/python3 python -I "$work/trials.py" --work "$work" "$@"; }
trials run leak --jobs 4
trials run typeahead --jobs 4
trials run widget-paste --jobs 2
trials run prompt --jobs 2
trials summary
