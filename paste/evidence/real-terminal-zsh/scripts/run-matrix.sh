#!/usr/bin/env bash
# Counted, untraced trials: N per terminal x payload x rc. Usage: run-matrix.sh N [TERMINAL ...]
set -uo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
n=$1
shift
terminals=("$@")
if (( ${#terminals[@]} == 0 )); then terminals=(wezterm stterm gnome-terminal); fi
for terminal in "${terminals[@]}"; do
    for payload in short large-start large-middle large-end; do
        for rc in stock noflsh; do
            "$here/run-cell.sh" "$terminal" "$payload" "$rc" "$n"
        done
    done
done
