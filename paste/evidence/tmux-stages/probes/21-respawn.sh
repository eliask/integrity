#!/bin/sh

# A pane respawned during a paste does not read the rest of the old paste.
# Derived from paste-recipients.sh.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader old 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" old

send_raw one '\033[200~ab'
wait_until recorded_is old '\033[200~ab' || invalid "the paste did not start: $(shown old)"
$INNER respawn-pane -k -t "$PANE" "$(reader new 'raw -echo' 1)" ||
    invalid 'respawn failed'
wait_ready "$PANE" new
send_raw one 'c\033[201~'
# Control: a typed key after the paste reaches the new process.
send_raw one z
wait_until recorded_has new z || invalid "a typed key did not reach the new process: $(shown new)"
recorded_is new z || fail "the new process read $(shown new)"
pass "the new process read $(shown new)"
