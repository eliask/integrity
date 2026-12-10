#!/usr/bin/env bash
# Rerun all measurements on Linux with Bash, zsh and uv on PATH (~45 minutes).
set -euo pipefail
if [[ $# != 1 ]]; then
    echo "Usage: $0 NEW_RESULTS_DIRECTORY" >&2
    exit 2
fi

scripts=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
mkdir -- "$1"
output=$(cd -- "$1" && pwd)
TMPDIR=$(mktemp -d "$output/tmp.XXXXXX")
export TMPDIR
trap 'rmdir -- "$TMPDIR"' EXIT
run_python=(uv run --offline --no-cache --no-project --python '>=3.13' python -I -B)

"${run_python[@]}" "$scripts/kernel_probe.py" > "$output/kernel-probe.jsonl"
"${run_python[@]}" "$scripts/exit_window.py" --runs 100 --out "$output/exit-window.jsonl"
"${run_python[@]}" "$scripts/run_trials.py" --runs 20 --jobs 4 --out "$output/trials.jsonl"
"${run_python[@]}" "$scripts/run_trials.py" --cases head-n1,read-exit \
    --modes gated,gated+5ms,gated+20ms,gated+parked,gated+proc --runs 60 --jobs 4 \
    --out "$output/trials-exit-race-60.jsonl"
"${run_python[@]}" "$scripts/throughput.py" --reps 5 --out "$output/throughput.jsonl"
