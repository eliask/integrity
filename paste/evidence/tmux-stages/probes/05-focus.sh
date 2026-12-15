#!/bin/sh

# A focus report inside a paste does not change the client's focus state.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
$INNER set -g focus-events on || invalid 'set failed'
attach_outer one
wait_ready "$PANE" pane

focused()
{
	case $($INNER display -p -c "$CLIENT" '#{client_flags}') in
	*focused*) echo yes ;;
	*) echo no ;;
	esac
}

# Control: typed reports change the focus state.
send_raw one '\033[O'
wait_for_output no focused || invalid 'a typed focus-out did not unfocus the client'
send_raw one '\033[I'
wait_for_output yes focused || invalid 'a typed focus-in did not focus the client'

send_raw one '\033[200~\033[O\033[201~z'
wait_until recorded_has pane z || fail "the pane did not read the key after the paste: $(shown pane)"
sleep 0.5
[ "$(focused)" = yes ] || fail "the pasted focus-out unfocused the client; the pane read $(shown pane)"
pass "the client stayed focused; the pane read $(shown pane)"
