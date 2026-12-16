#!/bin/sh
# Reproduce alacritty/alacritty#9131 on a Wayland session (sway here).
#
# Same test as repro-x11.sh: for each of no control byte, ^C (0x03), ^\ (0x1c)
# and ^Z (0x1a) it puts
#   echo one<CTRL><newline>touch /tmp/alacritty-9131-ran<newline>
# on the clipboard, opens Alacritty running the given shell, pastes with
# Ctrl+Shift+V, and reports whether the second line ran without an Enter
# keystroke. Under Bash the tty raises SIGQUIT/SIGTSTP on ^\/^Z and flushes the
# queued "\e[200~"; zsh's ZLE disables those bytes while editing.
#
# Usage: repro-wayland.sh /path/to/alacritty /bin/bash   (or .../zsh)
# Needs: wl-clipboard (wl-copy), wtype, and a running Wayland session. Window
# focus uses swaymsg when present; on other compositors it relies on the new
# window getting focus.
set -eu
alacritty=$1 shell=$2
marker=/tmp/alacritty-9131-ran
case $shell in *zsh*) set -- -f ;; *) set -- --norc --noprofile ;; esac

for spec in 'none:' '^C:\003' '^\:\034' '^Z:\032'; do
    name=${spec%%:*} octal=${spec#*:}
    rm -f "$marker"
    printf 'echo one%b\ntouch %s\n' "$octal" "$marker" | wl-copy
    "$alacritty" --title alacritty-9131 -e "$shell" "$@" >/dev/null 2>&1 &
    pid=$!
    if command -v swaymsg >/dev/null 2>&1; then
        until swaymsg -t get_tree | grep -q alacritty-9131; do sleep 0.2; done
        swaymsg '[title="^alacritty-9131$"] focus' >/dev/null 2>&1 || true
    else
        sleep 2
    fi
    sleep 2   # let the shell draw its prompt and enable bracketed paste
    wtype -s 150 -M ctrl -M shift -k V -m shift -m ctrl -s 700
    sleep 3   # observation window; raise both sleeps on a slow or loaded machine
    [ -e "$marker" ] && verdict='RAN the second line' || verdict='did nothing'
    printf '%-4s %s\n' "$name" "$verdict"
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
done
rm -f "$marker"
