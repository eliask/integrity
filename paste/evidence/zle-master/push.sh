#!/usr/bin/env bash
# Runs on the host. Send a git archive of each branch of zsh-src, plus build.sh and trials.py,
# to WORK in the VM (default ~/zwp). Nothing is built or run on the host.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
vm=(bash "$here/../vm-u2604/vm.sh" ssh)
work=${WORK:-zwp}
stage=$(mktemp -d "$here/stage.XXXXXX")
trap 'rm -rf -- "$stage"' EXIT
mkdir -p -- "$stage/src"
declare -A branch=([stock]=master [leak-candidate]=leak-candidate [leak-fix]=leak-fix
    [noflsh]=noflsh [noflsh-scan]=noflsh-scan
    [noflsh-scan2]=noflsh-scan2)
for variant in "${!branch[@]}"; do
    git -C "$here/zsh-src" archive --format=tar -o "$stage/src/$variant.tar" "${branch[$variant]}"
done
git -C "$here/zsh-src" rev-parse master >"$stage/src/MASTER"
cp -- "$here/build.sh" "$here/trials.py" "$stage/"
tar -C "$stage" -cf - . | "${vm[@]}" "mkdir -p $work && tar -C $work -xf -"
"${vm[@]}" "ls -la $work $work/src"
