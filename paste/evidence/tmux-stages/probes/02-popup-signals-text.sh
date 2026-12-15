#!/bin/sh

# The same as 01 on the capture-all-keys path: a display-popup -E popup, which
# has no cancel keys, runs a canonical reader with signals on.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner 'sleep 300'
attach_outer one

popup() # NAME
{
	$INNER display-popup -E -c "$CLIENT" -w 60 -h 6 \
	    "$(popup_reader "$1" -echo 1)" &
	POPUP=$!
	wait_for_text "ready-$1" $OUTER capture-pane -p -t one ||
	    invalid "popup $1 did not start"
	check_signals "$1"
}

# Control: a typed ^C interrupts the popup's reader, which closes the popup.
popup control
send_raw one '\003'
wait_for_exit "$POPUP" || invalid 'a typed ^C did not interrupt the popup reader'

popup text
send_raw one '\033[200~a\003b\034c\032d\033[201~'
send_raw one '\r'

line_done()
{
	process_exited "$POPUP" || recorded_has text '\n'
}
wait_until line_done || fail "no line reached the popup: $(shown text)"
process_exited "$POPUP" && fail "the paste interrupted the popup reader: $(shown text)"
if recorded_is text '\033[200~a^Cb^\\c^Zd\033[201~\n' ||
    recorded_is text 'a^Cb^\\c^Zd\n'; then
	pass 'the popup read a^Cb^\c^Zd as text'
fi
fail "the popup read $(shown text)"
