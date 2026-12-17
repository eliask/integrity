#!/usr/bin/env bash
# Runs inside the VM. Build every WORK/src/VARIANT.tar (a git archive of zsh) into WORK/VARIANT.
# Build trees stay in WORK/tree-VARIANT so `make check` can run there. Logs go to WORK/log.
set -euo pipefail
work=$(cd -- "${1:?usage: build.sh WORK [VARIANT...]}" && pwd)
shift
mkdir -p -- "$work/noetc" "$work/log"   # noetc stays empty: no global startup files
variants=("$@")
if ((${#variants[@]} == 0)); then
    for t in "$work"/src/*.tar; do variants+=("$(basename -- "$t" .tar)"); done
fi
for variant in "${variants[@]}"; do
    tree=$work/tree-$variant
    rm -rf -- "$tree" "$work/$variant"
    mkdir -p -- "$tree"
    tar -C "$tree" -xf "$work/src/$variant.tar"
    (
        cd -- "$tree"
        ./Util/preconfig >"$work/log/preconfig-$variant.log" 2>&1
        # configure probes tcsetpgrp() on its own terminal and, run without one, compiles out
        # job control: --with-tcsetpgrp keeps it.
        ./configure --prefix="$work/$variant" --enable-etcdir="$work/noetc" --with-tcsetpgrp \
            --disable-gdbm --disable-pcre --disable-cap >"$work/log/configure-$variant.log" 2>&1
        if grep -E "^#define (BROKEN_TCSETPGRP|BROKEN_POSIX_SIGSUSPEND|BROKEN_KILL_ESRCH)" config.h
        then echo "configure probes failed; see $work/log/configure-$variant.log" >&2; exit 1; fi
        make -j"$(nproc)" -C Src >"$work/log/make-$variant.log" 2>&1
        make install.bin install.modules >"$work/log/install-$variant.log" 2>&1
    )
    "$work/$variant/bin/zsh" -fc 'print -r -- "$0: zsh $ZSH_VERSION"' "$variant"
done
