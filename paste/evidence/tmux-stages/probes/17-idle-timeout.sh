#!/bin/sh

# An unfinished paste ends after five seconds without input, with no further
# input: the pane reads the closing marker on its own.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" pane

# Control: a closing marker from the terminal reaches the reader.
send_raw one '\033[200~x\033[201~'
wait_until recorded_is pane '\033[200~x\033[201~' ||
    invalid "a complete paste read as $(shown pane)"

send_raw one '\033[200~ab'
start=$(now_ms)
want pane '\033[200~x\033[201~\033[200~ab\033[201~'
poll_ms "$start" 20000 has_wanted pane
elapsed=$(($(now_ms) - start))
has_wanted pane || fail "no end after $elapsed ms: $(shown pane)"
[ "$elapsed" -ge 4500 ] || fail "the end came after only $elapsed ms"
pass "the end came $elapsed ms after the last input"
