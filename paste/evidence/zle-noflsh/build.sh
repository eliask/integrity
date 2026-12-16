#!/usr/bin/env bash
# Build zsh 5.9 twice, stock and with noflsh.patch, into WORK/stock and WORK/patched.
# WORK defaults to target/zle-noflsh in the repository. Nothing is installed elsewhere.
# Needs curl (unless WORK/zsh-5.9.tar.xz is already there), xz, patch, a C compiler and
# ncurses headers.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd -- "$here/../../.." && pwd)
work=${1:-$repo/target/zle-noflsh}
mkdir -p -- "$work"
work=$(cd -- "$work" && pwd)

# The zsh.org release, signed by the zsh release key (dana, 7CA7 ECAA F062 16B9 0F89 4146 ACF8
# 146C AE8C BBC4). Its Src/ matches git tag zsh-5.9, commit 73d317384c9225e46d66444f93b46f0fbe7084ef.
tarball=$work/zsh-5.9.tar.xz
[[ -f $tarball ]] || curl -sSfL -o "$tarball" https://www.zsh.org/pub/old/zsh-5.9.tar.xz
echo "9b8d1ecedd5b5e81fbf1918e876752a7dd948e05c1a0dba10ab863842d45acd5  $tarball" | sha256sum -c -

mkdir -p -- "$work/noetc"   # empty, so neither shell reads global startup files

for variant in stock patched; do
    src=$work/src-$variant
    rm -rf -- "$src" "$work/$variant"
    mkdir -p -- "$src"
    tar -C "$src" -xJf "$tarball"
    if [[ $variant == patched ]]; then
        patch -d "$src/zsh-5.9" -p1 --no-backup-if-mismatch -s < "$here/noflsh.patch"
    fi
    (
        cd -- "$src/zsh-5.9"
        # GCC 15 rejects zsh 5.9's old-style configure probes ("return type defaults to int"),
        # so they fail and zsh picks broken fallbacks, such as pause() in place of sigsuspend(),
        # which hangs command substitution. gnu17 and -fpermissive give the probes the
        # behaviour of older compilers. configure probes tcsetpgrp() on its own terminal and,
        # run without one, would compile out job control: --with-tcsetpgrp keeps it.
        CFLAGS="-O2 -std=gnu17 -fpermissive" ./configure --prefix="$work/$variant" \
            --enable-etcdir="$work/noetc" --with-tcsetpgrp \
            --disable-gdbm --disable-pcre --disable-cap >"$work/configure-$variant.log" 2>&1
        if grep -E "^#define (BROKEN_TCSETPGRP|BROKEN_POSIX_SIGSUSPEND|BROKEN_KILL_ESRCH)" config.h
        then echo "configure probes failed; see $work/configure-$variant.log" >&2; exit 1; fi
        # The zsh/termcap module (the echotc builtin) does not compile against ncurses 6.5 or
        # newer headers. ZLE does not use it.
        sed -i 's|^\(name=zsh/termcap .*\)link=[a-z]*|\1link=no|' config.modules
        make -j"$(nproc)" >"$work/make-$variant.log" 2>&1
        make install.bin install.modules >"$work/install-$variant.log" 2>&1
    )
    rm -rf -- "$src"
    "$work/$variant/bin/zsh" -fc 'print -r -- "$0: zsh $ZSH_VERSION ($ZSH_PATCHLEVEL)"' "$variant"
done
