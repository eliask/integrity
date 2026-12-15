#!/bin/sh

# Typed control keys still work: they reach a raw reader as bytes, a typed ^C
# interrupts a canonical reader, and C-b runs a prefix binding.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader raw 'raw -echo' 1)"
$INNER set -g remain-on-exit on || invalid 'set failed'
$INNER bind x set -g @prefix hit || invalid 'bind failed'
attach_outer one
wait_ready "$PANE" raw

# Control: the reader records typed input.
send_raw one k
wait_until recorded_is raw k || invalid "a typed k read as $(shown raw)"

send_raw one '\001\003\034\032\004\025\r'
wait_until recorded_is raw 'k\001\003\034\032\004\025\r' ||
    fail "typed controls read as $(shown raw)"

send_raw one '\002x'
wait_until option_is @prefix hit || fail 'typed C-b x did not run its binding'

$INNER respawn-pane -k -t "$PANE" "$(reader canonical -echo 1)" ||
    invalid 'respawn failed'
wait_ready "$PANE" canonical
check_signals canonical
send_raw one '\003'
wait_until pane_dead "$PANE" || fail 'a typed ^C did not interrupt a canonical reader'
pass 'typed controls arrived raw, ^C interrupted, C-b x ran'
