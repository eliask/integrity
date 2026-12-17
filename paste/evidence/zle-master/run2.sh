#!/usr/bin/env bash
# Runs inside the VM after run-all.sh: the corrected scan (noflsh-scan2) on every paste and
# typeahead cell, and the first scan again on the widget-paste cells, into a fresh results dir.
set -euo pipefail
work=$(cd -- "${1:-$HOME/zwp}" && pwd)
[[ -d $work/results-run1 ]] || mv -- "$work/results" "$work/results-run1"
rm -rf -- "$work/results" "$work/summary.jsonl"
trials() { uv run --offline --no-project --python /usr/bin/python3 python -I "$work/trials.py" --work "$work" "$@"; }
trials run typeahead --jobs 4 --builds noflsh-scan2
trials run widget-paste --jobs 2 --builds noflsh-scan,noflsh-scan2
trials run prompt --jobs 2 --builds noflsh-scan2
trials summary
