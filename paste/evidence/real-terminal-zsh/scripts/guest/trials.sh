#!/usr/bin/env bash
# Guest side: paste one payload with a terminal's own paste shortcut into a fresh zsh
# prompt, N valid trials, each in a new terminal window. Run under xvfb-run and
# dbus-run-session.
# Usage: trials.sh TERMINAL PAYLOAD RC N TRACE OUT
#   RC is stock (empty .zshrc) or noflsh (.zshrc runs `stty noflsh`).
#   TRACE is none, strace (the terminal's writes to the pty master, with contents) or
#   bpf (trace.bt: timing of those writes, zsh's reads and the SIGINT).
# Writes OUT/trials.tsv: trial, ran, bytes zsh read after the paste, noflsh at the
# prompt, time until zsh stopped reading.
set -euo pipefail

terminal=$1 payload=$2 rc=$3 n=$4 trace=$5 out=$6
here=$(cd -- "$(dirname -- "$0")" && pwd)
title=rtz-term
marker=/tmp/rtz/ran
export LANG=C.UTF-8 LIBGL_ALWAYS_SOFTWARE=1 GDK_BACKEND=x11 QT_QPA_PLATFORM=xcb XDG_SESSION_TYPE=x11
unset WAYLAND_DISPLAY
XDG_RUNTIME_DIR=$(mktemp -d /tmp/rtz-runtime.XXXXXXXX)
export XDG_RUNTIME_DIR
mkdir -p "$out" /tmp/rtz
export PATH="$HOME/.local/bin:$PATH"
python=(uv run --offline --no-project --python /usr/bin/python3 python -I)

cleanup() {
    local jobs
    jobs=$(jobs -p)
    if [[ -n $jobs ]]; then kill $jobs 2>/dev/null || true; fi
    wait || true
    rm -rf -- "$XDG_RUNTIME_DIR"
}
trap cleanup EXIT

wait_for() {
    local seconds=$1 description=$2
    local deadline=$((SECONDS + seconds))
    shift 2
    while (( SECONDS < deadline )); do
        if "$@"; then return 0; fi
        sleep .05
    done
    printf 'Timed out waiting for %s.\n' "$description" >&2
    return 1
}
openbox_ready() { [[ $(xprop -root -notype _NET_SUPPORTING_WM_CHECK) == *'window id #'* ]]; }
selection_ready() {
    xclip -selection clipboard -target UTF8_STRING -out 2>/dev/null | cmp -s "$payload" -
}
x_window() { xdotool search --onlyvisible --name "$title" 2>/dev/null | head -n 1; }
window_found() { [[ -n $(x_window) ]]; }
window_gone() { [[ -z $(x_window) ]]; }
zle_active() { stty -F "$1" -a 2>/dev/null | grep -Eq '(^| )-icanon( |;|$)'; }
now_ms() { echo $(( $(date +%s%N) / 1000000 )); }
rchar() { awk '$1 == "rchar:" {print $2}' "/proc/$1/io"; }

# Print "PID FD" for each open pty master whose slave is /dev/pts/$1.
master_fds() {
    local link pid fd
    for link in /proc/[0-9]*/fd/*; do
        [[ $(readlink "$link" 2>/dev/null) == /dev/ptmx ]] || continue
        pid=${link#/proc/} pid=${pid%%/*} fd=${link##*/}
        if grep -qx "tty-index:	$1" "/proc/$pid/fdinfo/$fd" 2>/dev/null; then
            echo "$pid $fd"
        fi
    done
}

openbox --sm-disable > "$out/desktop.log" 2>&1 &
wait_for 30 Openbox openbox_ready
dbus-update-activation-environment DISPLAY XAUTHORITY GDK_BACKEND XDG_RUNTIME_DIR \
    XDG_SESSION_TYPE LIBGL_ALWAYS_SOFTWARE

xclip -quiet -selection clipboard -target UTF8_STRING -in < "$payload" > "$out/xclip.log" 2>&1 &
wait_for 30 'clipboard ownership' selection_ready

printf 'trial\tran\tzsh_read\tnoflsh\tsettle_ms\n' > "$out/trials.tsv"
valid=0 attempt=0
while (( valid < n && attempt < 2 * n )); do
    attempt=$((attempt + 1))
    t=$out/trial-$attempt
    mkdir -p "$t/zdot"
    case $rc in
        stock) : > "$t/zdot/.zshrc" ;;
        noflsh) echo 'stty noflsh' > "$t/zdot/.zshrc" ;;
    esac
    rm -f -- "$marker"
    launch=("$here/launch.sh" "$t" "$t/zdot")
    case $terminal in
        wezterm)
            client=(wezterm --config enable_wayland=false --config 'front_end="Software"'
                --config check_for_updates=false start --always-new-process -- "${launch[@]}") ;;
        stterm) client=(stterm -t "$title" -e "${launch[@]}") ;;
        gnome-terminal) client=(gnome-terminal --wait --title="$title" -- "${launch[@]}") ;;
        # Without its default confirm action kitty pastes as after choosing Paste anyway.
        kitty) client=(kitty --title "$title" -o paste_actions=quote-urls-at-prompt "${launch[@]}") ;;
        *) echo "Unknown terminal $terminal" >&2; exit 2 ;;
    esac
    "${client[@]}" > "$t/terminal.log" 2>&1 &
    client_pid=$!
    if ! wait_for 30 'zsh to start' test -s "$t/zsh.pid"; then
        # GNOME Terminal's server sometimes refuses a window while it is exiting.
        printf 'Trial %d: the terminal started no shell; not counted.\n' "$attempt" >> "$out/invalid.log"
        kill "$client_pid" 2>/dev/null || true
        wait "$client_pid" 2>/dev/null || true
        sleep 2
        continue
    fi
    zpid=$(< "$t/zsh.pid")
    tty=$(readlink "/proc/$zpid/fd/0")
    wait_for 30 'the zsh line editor' zle_active "$tty"
    wait_for 30 'the terminal window' window_found
    win=$(x_window)
    xdotool windowmove "$win" 350 100 windowsize "$win" 560 420
    timeout 10s xdotool windowactivate --sync "$win"
    sleep .5
    stty -F "$tty" -a > "$t/stty.txt"
    noflsh=0
    if grep -Eq '(^| )noflsh( |;|$)' "$t/stty.txt"; then noflsh=1; fi

    tracer=
    if [[ $trace != none ]]; then
        master_fds "${tty#/dev/pts/}" > "$t/master.txt"
        read -r mpid _ < "$t/master.txt"
    fi
    if [[ $trace == strace ]]; then
        fds=$(awk -v p="$mpid" '$1 == p {print $2}' "$t/master.txt" | paste -sd,)
        strace -f -ttt -T -e trace=write,writev,pwrite64,pwritev,pwritev2 -e trace-fds="$fds" \
            -s 65536 -xx -o "$t/strace.txt" -p "$mpid" 2> "$t/strace.log" &
        tracer=$!
        sleep 1
    elif [[ $trace == bpf ]]; then
        fds=($(awk -v p="$mpid" '$1 == p {print $2}' "$t/master.txt"))
        fds+=("$fds" "$fds")
        sudo bpftrace "$here/trace.bt" "$mpid" "$zpid" "${fds[@]:0:3}" > "$t/bpf.txt" 2> "$t/bpf.log" &
        tracer=$!
        wait_for 60 bpftrace grep -qs '^Attaching' "$t/bpf.txt"
        sleep .5
    fi

    before=$(rchar "$zpid")
    start=$(now_ms)
    xdotool key --clearmodifiers ctrl+shift+v
    last=$before stable=$start
    while :; do
        sleep .1
        current=$(rchar "$zpid")
        tick=$(now_ms)
        if [[ $current != "$last" ]]; then last=$current stable=$tick; fi
        if (( tick - start >= 2000 && tick - stable >= 1000 )) || (( tick - start >= 20000 )); then
            break
        fi
    done
    ran=0
    if [[ -e $marker ]]; then ran=1; fi
    read_bytes=$((last - before))
    if (( attempt == 1 )); then "${python[@]}" "$here/shot.py" "$t/screen.png" || true; fi
    if [[ $trace == strace ]]; then
        kill -INT "$tracer" 2>/dev/null || true
    elif [[ $trace == bpf ]]; then
        sudo pkill -INT -x bpftrace || true
    fi
    if [[ -n $tracer ]]; then wait "$tracer" 2>/dev/null || true; fi

    kill -KILL "$zpid" 2>/dev/null || true
    for ((i = 0; i < 100; i++)); do
        kill -0 "$client_pid" 2>/dev/null || break
        sleep .05
    done
    kill "$client_pid" 2>/dev/null || true
    wait "$client_pid" 2>/dev/null || true
    wait_for 10 'the window to close' window_gone || true

    if (( read_bytes > 0 )); then
        valid=$((valid + 1))
        printf '%d\t%d\t%d\t%d\t%d\n' "$attempt" "$ran" "$read_bytes" "$noflsh" "$((stable - start))" \
            >> "$out/trials.tsv"
    else
        printf 'Trial %d: zsh read nothing after the paste; not counted.\n' "$attempt" >> "$out/invalid.log"
    fi
done
printf '%s %s %s: %d valid of %d attempts\n' "$terminal" "${payload##*/}" "$rc" "$valid" "$attempt"
