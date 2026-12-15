#!/bin/sh

# Default signal characters (^C ^\ ^Z) in a bracketed paste reach the pane as
# text: a canonical reader with signals on stays alive and reads visible
# characters.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader control -echo 1)"
$INNER set -g remain-on-exit on || invalid 'set failed'
attach_outer one
wait_ready "$PANE" control
check_signals control

# Control: a typed ^C interrupts the reader.
send_raw one '\003'
wait_until pane_dead "$PANE" || invalid 'a typed ^C did not interrupt the reader'

$INNER respawn-pane -k -t "$PANE" "$(reader text -echo 1)" ||
    invalid 'respawn failed'
wait_ready "$PANE" text
check_signals text
send_raw one '\033[200~a\003b\034c\032d\033[201~'
send_raw one '\r'

line_done()
{
	pane_dead "$PANE" || recorded_has text '\n'
}
wait_until line_done || fail "no line reached the reader: $(shown text)"
pane_dead "$PANE" && fail "the paste interrupted the reader: $(shown text)"
if recorded_is text '\033[200~a^Cb^\\c^Zd\033[201~\n' ||
    recorded_is text 'a^Cb^\\c^Zd\n'; then
	pass 'the reader read a^Cb^\c^Zd as text'
fi
fail "the reader read $(shown text)"
