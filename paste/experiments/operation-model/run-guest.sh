#!/usr/bin/env bash
# Run the operation-model histories in a guest; the host only copies files in and rows out.
#   run-guest.sh linux618|suite OUT    conformance.py om-* cases on Linux, rows in OUT/<guest>.jsonl
#   run-guest.sh openbsd77 OUT         bsdrecord.c on OpenBSD, events in OUT/openbsd77.events.jsonl
#   run-guest.sh controls OUT          both guests, then controls.jsonl from the rows
#   run-guest.sh records linux618|openbsd77 OUT
#                                      bsdrecord.c record comparison: every cell and the successor
#                                      histories on each transport the guest has, into OUT/records-<guest>/
#                                      (run it under the guest's run.lock: the cost cell is a timing run)
# Extra arguments after OUT go to conformance.py (for example --deterministic-runs 1).
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
repo=$(cd -- "$here/../../.." && pwd)
guest=${1:?usage: run-guest.sh linux618|suite|openbsd77|controls|records GUEST OUT}
out_guest=
if [[ $guest == records ]]; then
    out_guest=${2:?records needs linux618 or openbsd77}
    shift
fi
out=${2:?OUT}
shift 2
mkdir -p "$out"

vm() {
    case $1 in
        suite) echo "$repo/target/vm-suite/vm.sh" ;;
        linux618) echo "$repo/target/vm-linux618/vm.sh" ;;
        openbsd77) echo "$repo/target/vm-openbsd77/vm.sh" ;;
    esac
}

linux() {
    local script name=$1
    shift
    script=$(vm "$name")
    tar -C "$repo" --exclude=__pycache__ -cf - paste/tests/conformance.py paste/tests/race-probes.py \
        paste/tests/process_probe.py paste/tests/cases paste/evidence/zellij/zj.py paste/experiments/operation-model |
        "$script" ssh 'rm -rf -- ~/om && mkdir -p ~/om && tar -C ~/om -xf -'
    {
        echo "guest: $name"
        "$script" ssh 'uname -srv; python3 --version; echo "vCPUs: $(nproc)"; cat /proc/loadavg'
    } > "$out/$name.env.txt"
    "$script" ssh "cd ~/om && python3 -I paste/tests/conformance.py --routes direct --shells bash \
        --cases om-interrupt-race,om-held-settings,om-canonical-overflow,om-atomic-undo,om-stale-interaction,om-stream-prefix \
        --out rows.jsonl --verdicts $*" > "$out/$name.log" 2>&1 || true
    "$script" ssh 'cat ~/om/rows.jsonl' > "$out/$name.jsonl"
    tail -n 20 "$out/$name.log"
}

openbsd() {
    local script
    script=$(vm openbsd77)
    export VM_USER=root
    "$script" ssh 'rm -rf -- om && mkdir om'
    "$script" ssh 'cat > om/bsdrecord.c' < "$here/bsdrecord.c"
    { "$script" ssh 'uname -a'; sha256sum "$here/bsdrecord.c"; } > "$out/openbsd77.env.txt"
    "$script" ssh 'cd om && cc -Wall -O0 -o bsdrecord bsdrecord.c -lutil' > "$out/openbsd77.build.txt" 2>&1
    "$script" ssh 'cd om && ./bsdrecord successor' > "$out/openbsd77.events.jsonl"
    wc -l "$out/openbsd77.events.jsonl"
}

records() {
    local name=$1 script t v dir=$out/records-$1 cold=
    script=$(vm "$name")
    mkdir -p "$dir"
    [[ $name == openbsd77 ]] && export VM_USER=root
    "$script" ssh 'rm -rf -- rc && mkdir rc'
    "$script" ssh 'cat > rc/bsdrecord.c' < "$here/bsdrecord.c"
    "$script" ssh 'cd rc && cc -Wall -O0 -o bsdrecord bsdrecord.c -lutil' > "$dir/build.txt" 2>&1
    {
        sha256sum "$here/bsdrecord.c"
        "$script" ssh 'uname -srvm; echo "vCPUs: $(sysctl -n hw.ncpu 2>/dev/null || nproc)"'
    } > "$dir/env.txt"
    # A file whose pages are not resident: OpenBSD drops them by remounting the empty /usr/obj.
    if [[ $name == openbsd77 ]]; then
        "$script" ssh 'dd if=/dev/urandom of=/usr/obj/cold.bin bs=4096 count=2 2>/dev/null; sync'
        cold="RC_COLDFILE=/usr/obj/cold.bin RC_COLD='umount /usr/obj && mount /usr/obj'"
        transports='remote seqpacket stream ttyframe'
    else
        "$script" ssh 'dd if=/dev/urandom of=/tmp/cold.bin bs=4096 count=2 2>/dev/null; sync'
        cold="RC_COLDFILE=/tmp/cold.bin"
        transports='seqpacket stream ttyframe'
    fi
    for t in $transports; do
        "$script" ssh "cd rc && $cold ./bsdrecord all $t" > "$dir/cells-$t.jsonl" 2> "$dir/cells-$t.err" || true
        for v in "" unread tagged "tagged unread"; do
            "$script" ssh "cd rc && ./bsdrecord successor $t $v" > "$dir/successor-$t-${v// /-}.jsonl" 2>> "$dir/successor.err" || true
        done
        wc -l "$dir/cells-$t.jsonl"
    done
}

case $guest in
    records) records "$out_guest" ;;
    linux618 | suite) linux "$guest" "$@" ;;
    openbsd77) openbsd ;;
    controls)
        linux linux618 --deterministic-runs 1
        openbsd
        (cd "$repo" && PASTE_OM_BSD_EVENTS="$out/openbsd77.events.jsonl" \
            uv run --offline --no-project python -I paste/tests/conformance.py --routes direct --shells bash \
            --cases om-successor --deterministic-runs 1 --out "$out/successor.jsonl" --verdicts)
        uv run --offline --no-project python -I "$here/controls.py" "$out/linux618.jsonl" "$out/successor.jsonl" \
            > "$here/controls.jsonl"
        wc -l "$here/controls.jsonl"
        ;;
    *) echo "unknown guest $guest" >&2; exit 2 ;;
esac
