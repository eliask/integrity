#!/bin/sh

# A pasted ^C does not cancel a default popup, whose cancel keys are Escape
# and ^C. The popup runs a raw reader, so ^C as input cannot signal it.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner 'sleep 300'
attach_outer one

popup() # NAME
{
	$INNER display-popup -c "$CLIENT" -w 60 -h 6 \
	    "$(popup_reader "$1" 'raw -echo' 1)" &
	POPUP=$!
	wait_for_text "ready-$1" $OUTER capture-pane -p -t one ||
	    invalid "popup $1 did not start"
}

# Control: a typed ^C closes the popup.
popup control
send_raw one '\003'
wait_for_exit "$POPUP" || invalid 'a typed ^C did not close the popup'

popup text
send_raw one '\033[200~a\003b\033[201~z'

closed_or_read()
{
	process_exited "$POPUP" || recorded_has text z
}
wait_until closed_or_read || fail "the popup neither closed nor read z: $(shown text)"
process_exited "$POPUP" && fail "the pasted ^C closed the popup: $(shown text)"
pass "the popup stayed open and read $(shown text)"
