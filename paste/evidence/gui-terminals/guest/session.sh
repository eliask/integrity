#!/usr/bin/env bash
set -euo pipefail

backend=$1 terminal=$2 action=$3 mode=${4:-off}
title='Paste byte recorder'
source_title='Paste drag source'
export PATH="$HOME/.local/bin:$PATH"
export LANG=C.UTF-8 LIBGL_ALWAYS_SOFTWARE=1
XDG_RUNTIME_DIR=$(mktemp -d /tmp/paste-runtime.XXXXXXXX)
export XDG_RUNTIME_DIR
export PASTE_BRACKETED_MODE="$mode"
system_python=(uv run --offline --no-project --python /usr/bin/python3 python -I)

pids=()
cleanup() {
    local pid
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    wait
    rm -rf -- "$XDG_RUNTIME_DIR"
}
trap cleanup EXIT
trap 'exit 124' TERM

wait_for() {
    local description=$1
    local deadline=$((SECONDS + 30))
    shift
    while (( SECONDS < deadline )); do
        if "$@"; then return; fi
        sleep .1
    done
    printf 'Timed out waiting for %s.\n' "$description" >&2
    return 1
}

wayland_ready() {
    local socket display
    for socket in "$XDG_RUNTIME_DIR"/sway-ipc.*.sock; do
        [[ -S $socket ]] || continue
        for display in "$XDG_RUNTIME_DIR"/wayland-*; do
            [[ -S $display ]] || continue
            export SWAYSOCK="$socket" WAYLAND_DISPLAY="${display##*/}"
            return 0
        done
    done
    return 1
}

openbox_ready() {
    [[ $(xprop -root -notype _NET_SUPPORTING_WM_CHECK) == *'window id #'* ]]
}

wayland_seat_ready() {
    swaymsg -r -t get_seats | jq -e --argjson capabilities "$1" \
        'any(.[]; .name == "seat0" and (.capabilities % 4 >= $capabilities))' >/dev/null
}

if [[ $backend == x11 ]]; then
    unset WAYLAND_DISPLAY
    export GDK_BACKEND=x11 QT_QPA_PLATFORM=xcb XDG_SESSION_TYPE=x11
    openbox --sm-disable > output/desktop.log 2>&1 &
    pids+=("$!")
    wait_for Openbox openbox_ready
    dbus-update-activation-environment DISPLAY XAUTHORITY
else
    unset DISPLAY XAUTHORITY
    export GDK_BACKEND=wayland QT_QPA_PLATFORM=wayland XDG_SESSION_TYPE=wayland
    WLR_BACKENDS=headless WLR_RENDERER=pixman sway -c "$PWD/sway.conf" > output/desktop.log 2>&1 &
    pids+=("$!")
    wait_for Sway wayland_ready
    dbus-update-activation-environment WAYLAND_DISPLAY
fi
dbus-update-activation-environment GDK_BACKEND XDG_RUNTIME_DIR XDG_SESSION_TYPE LIBGL_ALWAYS_SOFTWARE PASTE_BRACKETED_MODE

if [[ $backend == wayland && ( $action != clipboard || $terminal == wezterm ) ]]; then
    "${system_python[@]}" -m pywayland.scanner -o protocols \
        -i /usr/share/wayland/wayland.xml ./wlr-virtual-pointer-unstable-v1.xml
fi
if [[ $backend == wayland && $terminal == wezterm ]]; then
    # WezTerm checks for a pointer and a keyboard during native Wayland startup.
    "${system_python[@]}" ./wayland_pointer.py idle > output/pointer.log 2>&1 &
    pids+=("$!")
    wtype -s 180000 > output/keyboard.log 2>&1 &
    pids+=("$!")
    wait_for 'the Wayland pointer and keyboard' wayland_seat_ready 3
fi

capture=$PWD/capture.sh
paste_key=ctrl+shift+v
case $terminal in
    xterm)
        launch=(xterm -T "$title"
            -xrm 'XTerm*VT100.translations: #override \n Ctrl Shift <Key>V: insert-selection(CLIPBOARD)'
            -e "$capture")
        ;;
    gnome-terminal) launch=(gnome-terminal --wait --title="$title" -- "$capture") ;;
    xfce4-terminal) launch=(xfce4-terminal --disable-server --title="$title" -x "$capture") ;;
    konsole) launch=(konsole --separate -p "tabtitle=$title" -e "$capture") ;;
    alacritty) launch=(alacritty --title "$title" -e "$capture") ;;
    kitty) launch=(kitty --title "$title" "$capture") ;;
    foot) launch=(foot --title "$title" "$capture") ;;
    stterm) launch=(stterm -t "$title" -e "$capture") ;;
    rxvt-unicode)
        launch=(urxvt -title "$title" -e "$capture")
        paste_key=ctrl+alt+v
        ;;
    sakura) launch=(sakura --title "$title" -e "$capture") ;;
    lxterminal) launch=(lxterminal --no-remote --title="$title" -e "$capture") ;;
    wezterm)
        enable_wayland=false
        if [[ $backend == wayland ]]; then enable_wayland=true; fi
        launch=(wezterm --config "enable_wayland=$enable_wayland" --config 'front_end="Software"'
            start --always-new-process -- "$capture")
        ;;
esac
"${launch[@]}" > output/terminal.log 2>&1 &
pids+=("$!")

recorder_ready() {
    [[ -s output/recorder.pid ]] && read -r recorder < output/recorder.pid && kill -0 "$recorder"
}
wait_for 'the raw recorder' recorder_ready
pids+=("$recorder")
rm output/recorder.pid

x_window() {
    xdotool search --onlyvisible --name "^$1" | head -n 1
}

wayland_window() {
    swaymsg -r -t get_tree | jq -e --arg title "$1" \
        'any(.. | objects; (.name? // "") | startswith($title))' >/dev/null
}

if [[ $backend == x11 ]]; then
    if ! target=$(wait_for 'the terminal window' x_window "$title"); then
        xwininfo -root -tree >> output/desktop.log
        exit 1
    fi
    xdotool windowmove "$target" 350 100 windowsize "$target" 560 420
    timeout 10s xdotool windowactivate --sync "$target"
else
    wait_for 'the terminal window' wayland_window "$title"
    swaymsg -q "[title=\"^$title\"] floating enable, resize set width 560 px height 420 px, move position 350 px 100 px, focus"
fi

selection_ready() {
    if [[ $backend == x11 ]]; then
        xclip -selection "$action" -target UTF8_STRING -out 2>/dev/null | cmp -s input.bin -
    else
        wl-paste "${selection[@]}" --type 'text/plain;charset=utf-8' --no-newline 2>/dev/null | cmp -s input.bin -
    fi
}

if [[ $action == drop ]]; then
    "${system_python[@]}" ./drag.py input.bin > output/drag.log 2>&1 &
    pids+=("$!")
elif [[ $backend == x11 ]]; then
    xclip -quiet -selection "$action" -target UTF8_STRING -in < input.bin > output/selection.log 2>&1 &
    pids+=("$!")
    wait_for 'X11 selection ownership' selection_ready
else
    selection=()
    if [[ $action == primary ]]; then
        selection=(--primary)
        if [[ $terminal != wezterm ]]; then
            # GTK requests primary offers through the keyboard-focused Wayland seat.
            wtype -s 60000 > output/keyboard.log 2>&1 &
            pids+=("$!")
            wait_for 'the Wayland keyboard' wayland_seat_ready 2
        fi
    fi
    wl-copy "${selection[@]}" --foreground --type 'text/plain;charset=utf-8' < input.bin > output/selection.log 2>&1 &
    pids+=("$!")
    wait_for 'Wayland selection ownership' selection_ready
fi

case $backend:$action in
    x11:clipboard) xdotool key --clearmodifiers "$paste_key" ;;
    x11:primary) xdotool mousemove --window "$target" 200 140 click 2 ;;
    x11:drop)
        source=$(wait_for 'the drag source window' x_window "$source_title")
        xdotool windowmove "$source" 30 150
        sleep .3
        xdotool mousemove --window "$source" 70 60 mousedown 1 sleep .2 \
            mousemove --window "$source" 110 60 sleep .3 \
            mousemove --window "$target" 200 140 sleep .5 mouseup 1
        ;;
    wayland:clipboard)
        key=V
        # Use VTE's clipboard binding that works with wtype's single-level keymap.
        case $terminal in gnome-terminal|xfce4-terminal|sakura|lxterminal) key=Insert ;; esac
        # Keep the keyboard on the seat while the terminal reads the clipboard.
        wtype -s 150 -M ctrl -M shift -k "$key" -m shift -m ctrl -s 700
        ;;
    wayland:primary|wayland:drop)
        if [[ $action == drop ]]; then
            wait_for 'the drag source window' wayland_window "$source_title"
        fi
        "${system_python[@]}" ./wayland_pointer.py "$action"
        ;;
esac

sleep 2
if [[ $backend == x11 ]]; then
    xwininfo -root -tree > output/windows.log 2>&1 || true
else
    swaymsg -r -t get_tree > output/windows.log 2>&1 || true
fi
kill -TERM "$recorder"
while kill -0 "$recorder" 2>/dev/null; do sleep .05; done
if [[ $action == drop && $(< output/drag.log) != *'Text drag started.'* ]]; then
    echo 'The GTK source did not start a text drag.' >&2
    exit 1
fi
