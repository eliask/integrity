#!/bin/sh

# A paste stays with the pane that read its start after select-pane makes
# another pane active.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader first 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" first
other=$($INNER splitw -d -t "$PANE" -P -F '#{pane_id}' \
    "$(reader other 'raw -echo' 1)") || invalid 'split failed'
wait_ready "$other" other

send_raw one '\033[200~ab'
wait_until recorded_is first '\033[200~ab' || invalid "the paste did not start: $(shown first)"
$INNER select-pane -t "$other" || invalid 'select-pane failed'
send_raw one 'cd\033[201~'
# Control: a typed key after the paste goes to the newly active pane.
send_raw one z
wait_until recorded_has other z || invalid "a typed key did not reach the other pane: $(shown other)"
recorded_is first '\033[200~abcd\033[201~' && recorded_is other z &&
    pass "first read $(shown first), other read $(shown other)"
fail "first read $(shown first), other read $(shown other)"
