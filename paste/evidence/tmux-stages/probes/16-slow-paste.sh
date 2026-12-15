#!/bin/sh

# A slow continuous paste, with gaps under five seconds and more than five
# seconds in total, stays text: a ^C six seconds in reaches the pane escaped,
# inside the one paste.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" pane

# Control: a typed ^C reaches the raw reader as the byte 03.
send_raw one '\003'
wait_until recorded_is pane '\003' || invalid "a typed ^C read as $(shown pane)"

send_raw one '\033[200~a'
t0=$(now_ms)
sleep 2
send_raw one b
t1=$(now_ms)
sleep 2
send_raw one c
t2=$(now_ms)
sleep 2
send_raw one '\003d\033[201~'
t3=$(now_ms)
for gap in $((t1 - t0)) $((t2 - t1)) $((t3 - t2)); do
	[ "$gap" -lt 4500 ] || invalid "a gap between chunks took $gap ms"
done
total=$((t3 - t0))
[ "$total" -gt 5500 ] || invalid "the ^C came only $total ms into the paste"
send_raw one z
wait_until recorded_has pane z || fail "the pane did not read the key after the paste: $(shown pane)"
recorded_is pane '\003\033[200~abc^Cd\033[201~z' ||
    fail "the ^C came $total ms in; the pane read $(shown pane)"
pass "the ^C came $total ms in; the pane read $(shown pane)"
