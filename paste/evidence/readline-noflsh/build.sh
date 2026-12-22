#!/usr/bin/env bash
# Build the eight programs that trials.py compares, into WORK/bin. WORK defaults to
# target/readline-noflsh in the repository; nothing is installed elsewhere.
#   bash-5.3-stock, bash-5.3-rltty                    Bash 5.3 patch 20, and with the rltty.c commit
#   bash-devel-stock, bash-devel-rltty, bash-devel-both
#                                                     Bash devel, with the rltty.c commit, with both
#   cbtest-stock, cbtest-rltty, cbtest-both           cbtest.c on static Readline devel, likewise
# Needs git, patch, a C compiler, make and ncurses headers. Sources are fetched from Savannah by
# commit ID, so Git's object hashes check them.
set -euo pipefail
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd -- "$here/../../.." && pwd)
work=${1:-$repo/target/readline-noflsh}
mkdir -p -- "$work"
work=$(cd -- "$work" && pwd)
jobs=$(nproc)

bash_53=9c465866b7d849378369ef700cbe2965aa9691e3      # bash master: Bash-5.3 patch 20
bash_devel=fbf370326daee095c7564cd4dca5150e0fb4b08c   # bash devel, 2026-12-21
readline_devel=dc3ab2d52bdbccedfcbab44f252ab805f1532805  # readline devel, 2026-12-11

# fetch NAME URL COMMIT: a bare repository WORK/git/NAME holding exactly COMMIT.
fetch() {
    local dir=$work/git/$1
    if ! git -C "$dir" cat-file -e "$3^{commit}" 2>/dev/null; then
        rm -rf -- "$dir"
        git init -q --bare "$dir"
        git -C "$dir" fetch -q --depth 1 "$2" "$3"
    fi
    [[ $(git -C "$dir" rev-parse "$3^{commit}") == "$3" ]]
}
fetch bash https://https.git.savannah.gnu.org/git/bash.git "$bash_53"
fetch bash-devel https://https.git.savannah.gnu.org/git/bash.git "$bash_devel"
fetch readline https://https.git.savannah.gnu.org/git/readline.git "$readline_devel"

# The first commit of the patch alone: the rltty.c change.
awk '/^From [0-9a-f]{40} /{n++} n==1' "$here/readline-noflsh.patch" >"$work/rltty.patch"

# tree NAME REPO COMMIT [PATCH DIR]: extract COMMIT to WORK/src/NAME, then apply PATCH in DIR.
tree() {
    local dest=$work/src/$1
    rm -rf -- "$dest"
    mkdir -p -- "$dest"
    git -C "$work/git/$2" archive "$3" | tar -x -C "$dest"
    if [[ $# -gt 3 ]]; then
        patch -d "$dest/$5" -p1 --no-backup-if-mismatch -s <"$4"
    fi
}
tree bash-5.3-stock bash "$bash_53"
tree bash-5.3-rltty bash "$bash_53" "$work/rltty.patch" lib/readline
tree bash-devel-stock bash-devel "$bash_devel"
tree bash-devel-rltty bash-devel "$bash_devel" "$work/rltty.patch" lib/readline
tree bash-devel-both bash-devel "$bash_devel" "$here/readline-noflsh.patch" lib/readline
tree readline-stock readline "$readline_devel"
tree readline-rltty readline "$readline_devel" "$work/rltty.patch" .
tree readline-both readline "$readline_devel" "$here/readline-noflsh.patch" .

mkdir -p -- "$work/bin"
for name in bash-5.3-stock bash-5.3-rltty bash-devel-stock bash-devel-rltty bash-devel-both; do
    (cd -- "$work/src/$name" && ./configure --quiet CFLAGS="-g -O2" && make -j"$jobs") \
        >"$work/build-$name.log" 2>&1 || { echo "build failed; see $work/build-$name.log" >&2; exit 1; }
    ln -sfn "../src/$name/bash" "$work/bin/$name"
done
for variant in stock rltty both; do
    src=$work/src/readline-$variant
    {
        (cd -- "$src" && ./configure --quiet --disable-shared CFLAGS="-g -O2" && make static)
        gcc -g -O2 -Wall -DREADLINE_LIBRARY -I "$src" -o "$work/bin/cbtest-$variant" "$here/cbtest.c" \
            "$src/libreadline.a" "$src/libhistory.a" -lncurses
    } >"$work/build-readline-$variant.log" 2>&1 \
        || { echo "build failed; see $work/build-readline-$variant.log" >&2; exit 1; }
done

for name in bash-5.3-stock bash-5.3-rltty bash-devel-stock bash-devel-rltty bash-devel-both; do
    printf '%s: ' "$name"; "$work/bin/$name" --norc --noprofile -c 'echo "$BASH_VERSION"'
done
ls -- "$work"/bin/cbtest-*
