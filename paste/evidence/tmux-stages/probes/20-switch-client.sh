#!/bin/sh

# A paste stays with the pane that read its start after switch-client moves
# the client to another session.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader first 'raw -echo' 1)"
other=$($INNER new -d -s other -x80 -y10 -P -F '#{pane_id}' \
    "$(reader other 'raw -echo' 1)") || invalid 'new-session failed'
attach_outer one
wait_ready "$PANE" first
wait_ready "$other" other

send_raw one '\033[200~ab'
wait_until recorded_is first '\033[200~ab' || invalid "the paste did not start: $(shown first)"
$INNER switch-client -c "$CLIENT" -t other || invalid 'switch-client failed'
wait_for_output other $INNER display -p -c "$CLIENT" '#{client_session}' ||
    invalid 'the client did not switch'
send_raw one 'cd\033[201~'
# Control: a typed key after the paste goes to the new session's pane.
send_raw one z
wait_until recorded_has other z || invalid "a typed key did not reach the other session: $(shown other)"
recorded_is first '\033[200~abcd\033[201~' && recorded_is other z &&
    pass "first read $(shown first), other read $(shown other)"
fail "first read $(shown first), other read $(shown other)"
