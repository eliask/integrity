#!/bin/sh

# A paste into a popup does not reach synchronized panes behind it.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader left 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" left
right=$($INNER splitw -d -t "$PANE" -P -F '#{pane_id}' \
    "$(reader right 'raw -echo' 1)") || invalid 'split failed'
wait_ready "$right" right
$INNER setw -t inner synchronize-panes on || invalid 'setw failed'

$INNER display-popup -E -c "$CLIENT" -w 40 -h 5 \
    "$(popup_reader pop 'raw -echo' 1)" &
popup=$!
wait_for_text ready-pop $OUTER capture-pane -p -t one || invalid 'no popup'
send_raw one '\033[200~xy\033[201~'
wait_until recorded_has pop xy || invalid "the popup did not read the paste: $(shown pop)"
barrier
$INNER display-popup -C -c "$CLIENT" || invalid 'display-popup -C failed'
wait_for_exit "$popup" || invalid 'the popup did not close'

# Control: a typed key reaches both synchronized panes.
send_raw one z
sync_read()
{
	recorded_has left z && recorded_has right z
}
wait_until sync_read || invalid "a typed key did not reach both panes: left $(shown left), right $(shown right)"
recorded_is left z && recorded_is right z &&
    pass "the popup read $(shown pop); left read z, right read z"
fail "the popup read $(shown pop); left read $(shown left), right read $(shown right)"
