#!/bin/bash
# runout.sh : output-direction probe. For each host x frame x write mode, run emit.exe in a pseudoconsole
# (conpty.exe built from the reach test's paste/experiments/operation-model/reach/conpty.c) and keep the bytes that came out of the pseudoconsole's output pipe.
W=${CONPTY_LATEST:?set CONPTY_LATEST to the WSL path of %LOCALAPPDATA%\\Temp\\conpty-latest}; WP=$(wslpath -w "$W")
cd $W; mkdir -p outrun
for h in "$@"; do
  if [ $h = inbox ]; then dll=kernel32; else dll="$WP\\$h\\conpty.dll"; fi
  for f in apc-64 apc-4096 apc-65536 dcs-64 dcs-4096 dcs-65536 osc-64 osc-4096 osc-65536 uservar title; do
    for c in 0 4096; do
      t=$h.$f.$c
      (sleep 6; printf '\0\0\0\0') | ./conpty.exe "$dll" "$WP\\outrun\\$t.out" "$WP\\outrun\\$t.in" "$WP\\outrun\\$t.pid" 100 30 "$WP\\emit.exe $WP\\frames\\$f.bin $c" >/dev/null 2>outrun/$t.err
    done
  done
done
