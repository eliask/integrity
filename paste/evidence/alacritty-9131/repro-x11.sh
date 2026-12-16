#!/bin/sh
# Reproduce alacritty/alacritty#9131 on an X11 session.
#
# For each of no control byte, ^C (0x03), ^\ (0x1c) and ^Z (0x1a) it puts
#   echo one<CTRL><newline>touch /tmp/alacritty-9131-ran<newline>
# on the clipboard, opens Alacritty running the given shell, pastes with
# Ctrl+Shift+V, and reports whether the second line ran (the marker appeared)
# without an Enter keystroke. ^\ and ^Z run it under Bash because the tty
# raises SIGQUIT/SIGTSTP and flushes the queued "\e[200~"; zsh's ZLE disables
# those bytes while editing, so nothing runs there.
#
# Usage: repro-x11.sh /path/to/alacritty /bin/bash   (or .../zsh)
# Needs: xclip, xdotool and a running X11 session (DISPLAY set).
set -eu
alacritty=$1 shell=$2
marker=/tmp/alacritty-9131-ran
case $shell in *zsh*) set -- -f ;; *) set -- --norc --noprofile ;; esac

for spec in 'none:' '^C:\003' '^\:\034' '^Z:\032'; do
    name=${spec%%:*} octal=${spec#*:}
    rm -f "$marker"
    printf 'echo one%b\ntouch %s\n' "$octal" "$marker" | xclip -selection clipboard
    "$alacritty" --title alacritty-9131 -e "$shell" "$@" >/dev/null 2>&1 &
    pid=$!
    until win=$(xdotool search --onlyvisible --name '^alacritty-9131$' 2>/dev/null); [ -n "${win:-}" ]; do sleep 0.2; done
    sleep 2   # let the shell draw its prompt and enable bracketed paste
    xdotool windowactivate --sync "$win" key --clearmodifiers ctrl+shift+v
    sleep 3   # observation window; raise both sleeps on a slow or loaded machine
    [ -e "$marker" ] && verdict='RAN the second line' || verdict='did nothing'
    printf '%-4s %s\n' "$name" "$verdict"
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
done
rm -f "$marker"
