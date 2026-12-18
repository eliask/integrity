#!/usr/bin/env bash
# Held-delivery cells (held.py) in a Linux guest, one repetition per hold of the guest lock.
#   run-held.sh linux618|mainline OUT REPS [held.py run options, for example --release late --comparators extproc]
# READERS="a b" limits the readers; JOBS=n runs n readers at once in the guest.
# Rows are appended to OUT/rows.jsonl; the guest's kernel and tools are written to OUT/env.txt. Each OUT
# has its own directory in the guest, so runs for different OUT can interleave at the lock.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
repo=$(cd -- "$here/../../.." && pwd)
guest=${1:?linux618|mainline}; out=${2:?OUT}; reps=${3:?REPS}
shift 3
case $guest in
    linux618) rig=$repo/target/vm-linux618 ;;
    mainline) rig=$repo/target/vm-linux-mainline ;;
    *) echo "unknown guest $guest" >&2; exit 2 ;;
esac
lock=$rig/run.lock
dir=held-$(basename "$out")
mkdir -p "$out"
tar -C "$here" -cf - literal.py observe.py held.py | flock "$lock" "$rig/vm.sh" ssh "rm -rf -- ~/$dir && mkdir ~/$dir && tar -C ~/$dir -xf -"
{
    flock "$lock" "$rig/vm.sh" ssh 'uname -srv; bash --version | head -1; zsh --version; python3 --version; echo "vCPUs: $(nproc)"; cat /proc/loadavg'
    sha256sum "$here/held.py" "$here/literal.py"
    echo "options: $*"
} > "$out/env.txt"
# JOBS=n runs n readers at once inside the one guest hold (readers are sharded round-robin).
jobs=${JOBS:-1}
for rep in $(seq "$reps"); do
    read -ra all <<< "${READERS:-cat bash-read bash-read-s zsh-read python-input bash-read-e python-readline bash-editor zsh-editor}"
    cmd="cd ~/$dir && rm -f rows*.jsonl;"
    for ((j = 0; j < jobs; j++)); do
        shard=""
        for ((i = j; i < ${#all[@]}; i += jobs)); do
            shard+="timeout 7200 python3 -I held.py run --out rows.$j.jsonl --readers ${all[i]} $* >> run.$j.log 2>&1; "
        done
        cmd+=" ( $shard ) &"
    done
    cmd+=" wait; cat rows.*.jsonl"
    flock "$lock" "$rig/vm.sh" ssh "$cmd" >> "$out/rows.jsonl"
    echo "rep $rep: $(wc -l < "$out/rows.jsonl") rows"
done
