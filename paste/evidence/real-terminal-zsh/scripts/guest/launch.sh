#!/bin/sh
# Started by the terminal: record the shell's PID, title the window, then become zsh.
# Usage: launch.sh TRIAL_DIR ZDOTDIR
echo $$ > "$1/zsh.pid"
printf '\033]0;rtz-term\007'
ZDOTDIR=$2 exec zsh -d -i
