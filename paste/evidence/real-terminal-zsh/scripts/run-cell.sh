#!/usr/bin/env bash
# Host side: run one cell in the VM and copy its results to results/CELL.
# Usage: RIG=DIR run-cell.sh TERMINAL PAYLOAD RC N [TRACE]
#   RIG is the directory holding vm.sh and the VM files (see the evidence page).
#   PAYLOAD is a name under payloads/ without .txt; RC is stock or noflsh;
#   TRACE is none (default), strace or bpf.
set -euo pipefail
base=$(cd -- "$(dirname -- "$0")/.." && pwd)
terminal=$1 payload=$2 rc=$3 n=$4 trace=${5:-none}
cell=$terminal-$payload-$rc
if [[ $trace != none ]]; then cell+=-$trace; fi
guest() { "${RIG:?set RIG to the rig directory}/vm.sh" ssh "$@"; }
tar -cf - -C "$base/scripts" guest -C "$base" payloads |
    guest 'rm -rf -- rtz/bin rtz/payloads && mkdir -p rtz && cd rtz && tar -xf - && mv guest bin'
# A fresh X server sometimes refuses Openbox right after the previous one exits. Such
# a failure comes before any trial, so the cell is started again.
for attempt in 1 2 3; do
    status=0
    guest "rm -rf -- rtz/out/$cell /tmp/rtz && cd rtz && xvfb-run -a -e \$HOME/rtz/xvfb.log \
        -s '-screen 0 1024x768x24' dbus-run-session -- timeout 1800s bash bin/trials.sh $terminal \
        \$HOME/rtz/payloads/$payload.txt $rc $n $trace \$HOME/rtz/out/$cell" || status=$?
    if (( status == 0 )); then
        break
    fi
    echo "Cell $cell exited with $status (attempt $attempt)" >&2
    if guest "test -e rtz/out/$cell/trials.tsv"; then break; fi
    sleep 2
done
rm -rf -- "${base:?}/results/$cell"
mkdir -p "$base/results/$cell"
guest "cp rtz/xvfb.log rtz/out/$cell/ 2>/dev/null; cd rtz/out/$cell && tar -cf - ." | tar -xf - -C "$base/results/$cell"
awk -F'\t' -v cell="$cell" 'NR > 1 {n++; ran += $2; nf += $4}
    END {printf "%s: ran %d/%d, noflsh at prompt %d/%d\n", cell, ran, n, nf, n}' \
    "$base/results/$cell/trials.tsv"
