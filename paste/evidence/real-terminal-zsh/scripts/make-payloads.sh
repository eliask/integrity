#!/usr/bin/env bash
# Write the clipboard payloads. Each has `echo one`, U+0003, LF, then the later line
# `echo ran >/tmp/rtz/ran` and LF. It is a builtin, so zsh forks nothing and its read
# count stays the number of bytes it read from the terminal. The large ones (about
# 16 KB) put 248 filler lines of 64 bytes before and after that pair; the U+0003 sits
# near the start, middle or end, or at about 3 KB or 5 KB, either side of the
# 4 KB input buffer of the Linux terminal line discipline.
set -euo pipefail
dir=$(cd -- "$(dirname -- "$0")/.." && pwd)/payloads
mkdir -p "$dir"
pair=$'echo one\x03\necho ran >/tmp/rtz/ran\n'
filler() {
    local k
    for ((k = $1; k < $2; k++)); do
        printf ': filler %04d %s\n' "$k" xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx
    done
}
printf '%s' "$pair" > "$dir/short.txt"
large() { { filler 0 "$2"; printf '%s' "$pair"; filler "$2" 248; } > "$dir/large-$1.txt"; }
large start 8
large 3k 48
large 5k 80
large middle 124
large end 248
for f in "$dir"/*.txt; do
    printf '%-18s %6d bytes, U+0003 at offset %d\n' "${f##*/}" "$(stat -c %s "$f")" \
        "$(grep -abo $'\x03' "$f" | cut -d: -f1)"
done
