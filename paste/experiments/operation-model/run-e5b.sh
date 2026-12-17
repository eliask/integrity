#!/usr/bin/env bash
# E5b cooperation cells in the stock v6.18 guest (real tmux, screen, zellij and OpenSSH on loopback).
#   run-e5b.sh OUT FAMILY[,FAMILY...] [ROUTE,ROUTE...] [HISTORY,...]
# The reference modules come from HEAD, so edits made meanwhile to reference/ by other work do not leak in;
# route.py, ttyapp.py and cooperation.py come from the working tree. Rows are copied to OUT/cells.jsonl.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
repo=$(cd -- "$here/../../.." && pwd)
out=${1:?OUT}; fams=${2:?FAMILY list}; routes=${3:-}; only=${4:-}
vm=$repo/target/vm-linux618/vm.sh lock=$repo/target/vm-linux618/run.lock
stage=$(mktemp -d)
git -C "$repo" archive HEAD paste/experiments/operation-model/reference | tar -x -C "$stage"
r=paste/experiments/operation-model/reference
cp "$here/reference/route.py" "$here/reference/ttyapp.py" "$here/reference/cooperation.py" "$stage/$r/"
mkdir -p "$out"
{ echo "head: $(git -C "$repo" rev-parse --short HEAD)"; sha256sum "$stage/$r"/*.py; } > "$out/stage.txt"
flock "$lock" "$vm" ssh 'rm -rf -- ~/e5b ~/e5b-out && mkdir -p ~/e5b ~/e5b-out && tar -C ~/e5b -xf -' < <(tar -C "$stage" -cf - "$r")
rm -rf -- "$stage"
flock "$lock" "$vm" ssh "uname -srv; tmux -V; ssh -V 2>&1; screen --version | head -1; ~/bin/zellij --version; nproc; cat /proc/loadavg" > "$out/env.txt"
flock "$lock" "$vm" ssh "cd ~/e5b/$r && PATH=\$HOME/bin:\$PATH python3 cooperation.py ~/e5b-out $fams $routes $only" > "$out/run.log" 2>&1 || true
flock "$lock" "$vm" ssh 'cat ~/e5b-out/cells.jsonl' > "$out/cells.jsonl" || true
tail -n 25 "$out/run.log"
