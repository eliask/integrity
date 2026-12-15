#!/bin/sh

# A paste after the prefix key does not run a prefix binding.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
$INNER bind x set -g @prefix hit || invalid 'bind failed'
attach_outer one
wait_ready "$PANE" pane

# Control: typed C-b x runs the binding.
send_raw one '\002x'
wait_until option_is @prefix hit || invalid 'typed C-b x did not run its binding'
$INNER set -gu @prefix || invalid 'set failed'

send_raw one '\002'
sleep 0.3
send_raw one '\033[200~x\033[201~'
barrier
option_is @prefix '' || fail "the pasted x ran the prefix binding; the pane read $(shown pane)"
pass "no binding ran; the pane read $(shown pane)"
