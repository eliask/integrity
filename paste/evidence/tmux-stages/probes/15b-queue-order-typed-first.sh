#!/bin/sh

# The reverse order of 15: a key typed while wait-for blocks the queue, then
# a popup opens and a paste arrives. Once the wait ends the popup must read
# the typed key before the paste. Not in the owner's list of rows.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner 'sleep 300'
attach_outer one
$INNER bind -n F1 set -g @waiting yes '\;' wait-for gate '\;' \
    set -g @released yes || invalid 'bind failed'
send_raw one '\033OP'
wait_until option_is @waiting yes || invalid 'F1 did not block the queue'
send_raw one w
barrier

$INNER display-popup -E -c "$CLIENT" -w 60 -h 6 \
    "stty raw -echo; echo ready; dd bs=1 count=4 of=$D/line 2>/dev/null" &
popup=$!
wait_for_text ready $OUTER capture-pane -p -t one || invalid 'no popup'
send_raw one '\033[200~xyz\033[201~'
barrier
$INNER wait-for -S gate || invalid 'wait-for -S failed'
wait_for_exit "$popup"
line=$(cat "$D/line" 2>/dev/null)
case $line in
*w*) ;;
*) invalid "the popup did not read the typed key: '$line'" ;;
esac
[ "$line" = wxyz ] || fail "the popup read '$line', expected 'wxyz'"
pass "the popup read '$line'"
