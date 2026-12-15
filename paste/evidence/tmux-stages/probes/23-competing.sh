#!/bin/sh

# A paste from a second client cannot interleave with a paste in progress.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
attach_outer one 1
attach_outer two 2
wait_ready "$PANE" pane

send_raw one '\033[200~ab'
wait_until recorded_is pane '\033[200~ab' || invalid "the paste did not start: $(shown pane)"
send_raw two '\033[200~XY\033[201~'
barrier two "$CLIENT2"
send_raw one 'c\033[201~'
barrier one "$CLIENT"
# Control: the second client can paste once the first paste has ended.
send_raw two '\033[200~PQ\033[201~'
wait_until recorded_has pane PQ || invalid "the second client could not paste: $(shown pane)"
recorded_is pane '\033[200~abc\033[201~\033[200~PQ\033[201~' &&
    pass "the second paste was refused: $(shown pane)"
recorded_is pane '\033[200~abc\033[201~\033[200~XY\033[201~\033[200~PQ\033[201~' &&
    pass "the second paste waited: $(shown pane)"
fail "the pane read $(shown pane)"
