#!/bin/sh
# Replay tty-keys-paste.sh's "A partial end marker resets the idle timer" case
# with the partial end \e[20 arriving 5.5 s after the start instead of 3 s, as a
# stalled host would deliver it: does the pane read what the failed run read?
# Run from a regress directory: TEST_TMUX=... sh late-partial-end.sh
PATH=/bin:/usr/bin
TERM=screen
export PATH TERM
INNER="$TEST_TMUX -LlateI$$ -f/dev/null"
OUTER="$TEST_TMUX -LlateO$$ -f/dev/null"
trap '$OUTER kill-server 2>/dev/null; $INNER kill-server 2>/dev/null' 0
$INNER new-session -d -s inner -x80 -y10 \
    "stty raw -echo; printf '\033[?2004h'; exec cat -v" || exit 1
$INNER set-option -g status off
$INNER set-option -g assume-paste-time 0
$INNER set-option -s escape-time 1000
$INNER unbind-key -a -T root
$INNER bind-key -n Escape send-keys -l E
$INNER bind-key -n a send-keys -l A
$OUTER new-session -d -s outer -x80 -y10 "$INNER attach -t inner" || exit 1
$OUTER set-option -g assume-paste-time 0
i=0
while [ "$($INNER display-message -p '#{bracket_paste_flag}')" != 1 ]; do
	[ "$i" -lt 100 ] || exit 1; sleep 0.05; i=$((i + 1))
done
send_raw() { $OUTER send-keys -H $(printf '%s' "$1" | od -An -v -tx1) || exit 1; }
send_raw "$(printf '\033[200~a')"
sleep 5.5
send_raw "$(printf '\033[20')"
sleep 3
send_raw '1~a'
sleep 1
echo "pane: $($INNER capture-pane -p | tr -d '\n')"
