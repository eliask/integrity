#!/bin/sh

# paste-buffer from the command line cannot write into a pane that is
# receiving a paste from a client.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
attach_outer one 1
wait_ready "$PANE" pane

$INNER set-buffer XY || invalid 'set-buffer failed'
send_raw one '\033[200~ab'
wait_until recorded_is pane '\033[200~ab' || invalid "the paste did not start: $(shown pane)"
$INNER paste-buffer -p -t "$PANE" 2>"$D/err"
status=$?
sleep 0.5
send_raw one 'c\033[201~'
barrier one
# Control: paste-buffer reaches the pane once the paste has ended.
$INNER set-buffer PQ || invalid 'set-buffer failed'
$INNER paste-buffer -p -t "$PANE" || invalid 'paste-buffer failed after the paste ended'
wait_until recorded_has pane PQ || invalid "paste-buffer did not reach the pane after the paste: $(shown pane)"
error=$(cat "$D/err")
recorded_is pane '\033[200~abc\033[201~\033[200~PQ\033[201~' &&
    pass "paste-buffer exited $status (${error:-no message}); the pane read $(shown pane)"
recorded_is pane '\033[200~abc\033[201~\033[200~XY\033[201~\033[200~PQ\033[201~' &&
    pass "paste-buffer waited for the paste to end: $(shown pane)"
fail "paste-buffer exited $status; the pane read $(shown pane)"
