#!/usr/bin/env bash
# Traced runs (not counted): 2 strace trials for write contents and 5 bpftrace trials for
# timing, per terminal and payload, stock zsh. Usage: run-traces.sh [TERMINAL ...]
set -uo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
terminals=("$@")
if (( $# == 0 )); then terminals=(wezterm stterm gnome-terminal); fi
for terminal in "${terminals[@]}"; do
    for payload in short large-start large-middle large-end; do
        "$here/run-cell.sh" "$terminal" "$payload" stock 2 strace
        "$here/run-cell.sh" "$terminal" "$payload" stock 5 bpf
    done
done
