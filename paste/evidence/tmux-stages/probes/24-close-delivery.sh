#!/bin/sh

# Detaching, locking or suspending the client closes delivery of its paste:
# the pane reads the closing marker before the five-second idle limit could
# end the paste. Pass detach, lock or suspend.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

action=$1
case $action in
detach|lock|suspend) ;;
*) invalid "unknown action '$action'" ;;
esac

start_inner "$(reader pane 'raw -echo' 1)"
$INNER set -g lock-command "touch $D/locked; exec sleep 300" ||
    invalid 'set failed'
attach_outer one
wait_ready "$PANE" pane

suspended()
{
	case $($INNER display -p -c "$CLIENT" '#{client_flags}') in
	*suspended*) return 0 ;;
	esac
	return 1
}

# The idle limit ends a paste at the earliest five seconds after its start,
# so an end within 4.5 s of sending the start comes from the action.
send_raw one '\033[200~ab'
start=$(now_ms)
wait_until recorded_is pane '\033[200~ab' || invalid "the paste did not start: $(shown pane)"
# Control: before the action, the paste is open.
has_end pane && invalid "the paste ended before the $action: $(shown pane)"
case $action in
detach)
	$INNER detach-client -t "$CLIENT" || invalid 'detach-client failed'
	wait_for_clients 0 $INNER || invalid 'the client did not detach'
	;;
lock)
	$INNER lock-client -t "$CLIENT" || invalid 'lock-client failed'
	wait_until test -f "$D/locked" || invalid 'the client did not lock'
	;;
suspend)
	$INNER suspend-client -t "$CLIENT" || invalid 'suspend-client failed'
	wait_until suspended || invalid 'the client did not suspend'
	;;
esac
acted=$(($(now_ms) - start))
[ "$acted" -lt 3500 ] ||
    invalid "the $action finished $acted ms after the paste started, too close to the idle limit"
want pane '\033[200~ab\033[201~'
poll_ms "$start" 4500 has_wanted pane
elapsed=$(($(now_ms) - start))
has_wanted pane ||
    fail "no end within $elapsed ms of the paste start after the $action: $(shown pane)"
pass "after the $action the end came $elapsed ms after the paste started"
