#!/bin/sh
# Build the programs of build.sh on OpenBSD (tested on 7.7), from source archives made on a host that
# could reach Savannah. On that host, after build.sh has fetched WORK/git:
#   git -C WORK/git/bash archive -o bash.tar.gz 9c465866b7d849378369ef700cbe2965aa9691e3
#   git -C WORK/git/bash-devel archive -o bash-devel.tar.gz fbf370326daee095c7564cd4dca5150e0fb4b08c
#   git -C WORK/git/readline archive -o readline.tar.gz dc3ab2d52bdbccedfcbab44f252ab805f1532805
# Copy those three files, readline-noflsh.patch and cbtest.c into DIR on the guest, then run
#   sh build-bsd.sh DIR
# It builds DIR/bin/bash-5.3-stock, bash-5.3-rltty, bash-devel-stock, bash-devel-both, and
# cbtest-stock and cbtest-both on static Readline devel. Needs a C compiler, GNU make (gmake) and
# bison: Bash devel ships no y.tab.c, and a parser that BSD yacc makes from parse.y crashes.
set -eu
command -v bison > /dev/null || { echo "build-bsd.sh needs bison" >&2; exit 1; }
work=$(cd -- "${1:?usage: build-bsd.sh DIR}" && pwd)
cd -- "$work"
jobs=$(sysctl -n hw.ncpu)
# The first commit of the patch alone: the rltty.c change.
awk '/^From [0-9a-f]+ /{n++} n==1' readline-noflsh.patch > rltty.patch

# tree NAME ARCHIVE [PATCH DIR]: extract ARCHIVE to src/NAME, then apply PATCH in DIR.
tree() {
    rm -rf -- "src/$1"
    mkdir -p -- "src/$1"
    tar -xzf "$2" -C "src/$1"
    if [ $# -gt 2 ]; then
        patch -d "src/$1/$4" -p1 -s < "$3"
    fi
}
tree bash-5.3-stock bash.tar.gz
tree bash-5.3-rltty bash.tar.gz rltty.patch lib/readline
tree bash-devel-stock bash-devel.tar.gz
tree bash-devel-both bash-devel.tar.gz readline-noflsh.patch lib/readline
tree readline-stock readline.tar.gz
tree readline-both readline.tar.gz readline-noflsh.patch .

mkdir -p bin
for name in bash-5.3-stock bash-5.3-rltty bash-devel-stock bash-devel-both; do
    # Bash's own malloc aborted at startup on OpenBSD 7.7 ("malloc: assertion botched"), so use the system's.
    (cd "src/$name" && ./configure --quiet --without-bash-malloc CFLAGS="-g -O2" && gmake -j"$jobs") \
        > "build-$name.log" 2>&1 ||
        { echo "build failed; see $work/build-$name.log" >&2; exit 1; }
    ln -sf "../src/$name/bash" "bin/$name"
done
for variant in stock both; do
    src=src/readline-$variant
    {
        (cd "$src" && ./configure --quiet --disable-shared CFLAGS="-g -O2" && gmake static)
        termcap=$(sed -n 's/^TERMCAP_LIB *= *//p' "$src/Makefile")
        cc -g -O2 -Wall -DREADLINE_LIBRARY -I "$src" -o "bin/cbtest-$variant" cbtest.c \
            "$src/libreadline.a" "$src/libhistory.a" $termcap
    } > "build-readline-$variant.log" 2>&1 ||
        { echo "build failed; see $work/build-readline-$variant.log" >&2; exit 1; }
done
for name in bash-5.3-stock bash-5.3-rltty bash-devel-stock bash-devel-both; do
    printf '%s: ' "$name"
    "bin/$name" --norc --noprofile -c 'echo "$BASH_VERSION"'
done
for variant in stock both; do
    "bin/cbtest-$variant" --version
done
