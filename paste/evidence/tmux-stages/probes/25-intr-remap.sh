#!/bin/sh

# A paste cannot raise SIGINT through a remapped intr character (stty intr %),
# which escaping leaves alone. Derived from paste-signals.sh.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader control '-echo intr %' 1)"
$INNER set -g remain-on-exit on || invalid 'set failed'
attach_outer one
wait_ready "$PANE" control
check_signals control

# Control: a typed % interrupts the reader.
send_raw one '%'
wait_until pane_dead "$PANE" || invalid 'a typed % did not interrupt the reader'

$INNER respawn-pane -k -t "$PANE" "$(reader text '-echo intr %' 1)" ||
    invalid 'respawn failed'
wait_ready "$PANE" text
check_signals text
send_raw one '\033[200~a%b\r\033[201~'
send_raw one 'typed\r'
done_reading()
{
	pane_dead "$PANE" || recorded_has text typed
}
wait_until done_reading || invalid "the reader read neither paste nor typed line: $(shown text)"
pane_dead "$PANE" && fail "the paste interrupted the reader: $(shown text)"
pass "the reader stayed alive and read $(shown text)"
