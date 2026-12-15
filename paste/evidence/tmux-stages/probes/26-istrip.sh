#!/bin/sh

# With ISTRIP on, a paste of a-breve (c4 83) cannot raise SIGINT: stripped,
# 83 becomes 03. Derived from paste-signals.sh.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader control '-echo istrip' 1)"
$INNER set -g remain-on-exit on || invalid 'set failed'
attach_outer one
wait_ready "$PANE" control
check_signals control

# Control: a typed a-breve interrupts the reader.
send_raw one '\0304\0203'
wait_until pane_dead "$PANE" || invalid 'a typed a-breve did not interrupt the reader'

$INNER respawn-pane -k -t "$PANE" "$(reader text '-echo istrip' 1)" ||
    invalid 'respawn failed'
wait_ready "$PANE" text
check_signals text
send_raw one '\033[200~\0304\0203\r\033[201~'
send_raw one 'typed\r'
done_reading()
{
	pane_dead "$PANE" || recorded_has text typed
}
wait_until done_reading || invalid "the reader read neither paste nor typed line: $(shown text)"
pane_dead "$PANE" && fail "the paste interrupted the reader: $(shown text)"
pass "the reader stayed alive and read $(shown text)"
