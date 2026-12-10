#!/usr/bin/env bash
set -euo pipefail

rig=$(cd -- "$(dirname -- "$0")" && pwd)
usage() {
    cat <<EOF
Usage: $0 {x11|wayland} TERMINAL {clipboard|primary|drop} [FIXTURE] [off|on]
Terminals: xterm, gnome-terminal, xfce4-terminal, konsole, alacritty,
           kitty, foot (Wayland), stterm, rxvt-unicode, sakura, lxterminal, wezterm
Fixtures are UTF-8 text. Control bytes other than tabs and line endings can
appear individually between their matching tags, for example <c00> and </c00>.
Defaults: fixtures/smoke.txt and bracketed paste off.
EOF
}

if [[ ${1:-} == --help ]]; then
    usage
    exit 0
fi
if (( $# < 3 || $# > 5 )); then
    usage >&2
    exit 2
fi
backend=$1 terminal=$2 action=$3 fixture=${4:-$rig/fixtures/smoke.txt} mode=${5:-off}
case $backend in x11|wayland) ;; *) usage >&2; exit 2 ;; esac
case $action in clipboard|primary|drop) ;; *) usage >&2; exit 2 ;; esac
case $mode in off|on) ;; *) usage >&2; exit 2 ;; esac
case $terminal in
    xterm|gnome-terminal|xfce4-terminal|konsole|alacritty|kitty|foot|stterm|rxvt-unicode|sakura|lxterminal|wezterm) ;;
    *) usage >&2; exit 2 ;;
esac
case $backend:$terminal in
    x11:foot|wayland:xterm|wayland:stterm|wayland:rxvt-unicode)
        printf '%s does not run on the %s backend.\n' "$terminal" "$backend" >&2
        exit 2
        ;;
esac

umask 077
UV_CACHE_DIR="$rig/vm/uv-cache" uv run --offline --no-project --python /usr/bin/python3 python -I - "$fixture" <<'PY'
from pathlib import Path
import sys

try:
    text = Path(sys.argv[1]).read_bytes().decode("utf-8")
except UnicodeDecodeError:
    sys.exit("Fixture must be valid UTF-8.")
if not text:
    sys.exit("Fixture is empty.")
for offset, character in enumerate(text):
    if character.isprintable() or character in "\t\r\n":
        continue
    code = ord(character)
    if code not in (*range(32), 0x7F, 0x85, 0x9B):
        sys.exit(f"Unsupported character U+{code:04X} at offset {offset}.")
    tag = f"c{code:02x}"
    if not (text.endswith(f"<{tag}>", 0, offset) and text.startswith(f"</{tag}>", offset + 1)):
        sys.exit(f"Control U+{code:04X} at offset {offset} needs matching tags.")
PY
results=${PASTE_RESULTS_DIR:-$rig/results}
mkdir -p "$results"
out=$(mktemp -d "$results/$backend-$terminal-$action.XXXXXXXX")
printf 'Results in %s\n' "$out"
cp -- "$fixture" "$out/input.bin"

guest() {
    "$rig/vm.sh" ssh "$@"
}
work=$(guest 'mktemp -d paste-case.XXXXXXXX')
[[ $work =~ ^paste-case\.[a-zA-Z0-9]+$ ]]
trap 'guest "rm -rf -- $work" </dev/null' EXIT
tar -cf - -C "$rig/guest" . -C "$out" input.bin | guest "cd $work && tar -xf -"

status=0
launcher=
if [[ $backend == x11 ]]; then
    launcher="xvfb-run -a -e output/xvfb.log -s '-screen 0 1024x768x24' "
fi
guest "cd $work && mkdir output && ${launcher}dbus-run-session -- timeout 150s bash ./session.sh $backend $terminal $action $mode > output/driver.log 2>&1" || status=$?
guest "cd $work/output && tar -cf - ." | tar -xf - -C "$out"
printf 'Input bytes (hex)\n'
od -An -v -tx1 "$out/input.bin"
if [[ -f $out/received.bin ]]; then
    if [[ -s $out/received.bin ]]; then
        printf 'Received bytes (hex)\n'
        od -An -v -tx1 "$out/received.bin"
    else
        printf 'Received no bytes.\n'
    fi
fi
if (( status != 0 )); then
    printf 'Case did not complete (exit %d).\n' "$status" >&2
    cat "$out/driver.log" >&2
fi
exit "$status"
