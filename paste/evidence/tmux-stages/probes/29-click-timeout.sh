#!/bin/sh

# Extra, not in the owner's list. A double click made just before a paste
# must not stop the idle limit from ending that paste while wait-for blocks
# the command queue. The click timer queues the DoubleClick key after the
# paste has started. Derived from the "click" case of paste-recipients.sh.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
$INNER set -g mouse on || invalid 'set failed'
$INNER bind -n DoubleClick1Pane send-keys -l D || invalid 'bind failed'
$INNER bind -n F1 run-shell -d 0.05 '\;' set -g @waiting yes '\;' \
    wait-for gate || invalid 'bind failed'
attach_outer one
wait_ready "$PANE" pane

click='\033[<0;2;3M\033[<0;2;3m'
send_raw one "$click$click\\033OP\\033[200~ab"
start=$(now_ms)
wait_until option_is @waiting yes || invalid 'F1 did not block the queue'
wait_until recorded_is pane '\033[200~ab' || invalid "the paste did not start: $(shown pane)"
want pane '\033[200~ab\033[201~'
poll_ms "$start" 12000 has_wanted pane
elapsed=$(($(now_ms) - start))
$INNER wait-for -S gate || invalid 'wait-for -S failed'
# Control: once the wait ends, the double click runs its binding.
wait_until recorded_has pane D || invalid "the double click never ran: $(shown pane)"
recorded_is pane '\033[200~ab\033[201~D' &&
    pass "the end came $elapsed ms after the paste started; the pane read $(shown pane)"
fail "no end in $elapsed ms while the queue waited; after the wait the pane read $(shown pane)"
