#!/bin/sh

# A terminal reply inside a paste does not update tmux state. The reply is a
# colour scheme report (DSR 997), which tmux applies whenever it reads one and
# shows as client_theme.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" pane

theme()
{
	$INNER display -p -c "$CLIENT" '#{client_theme}'
}

# Control: typed reports set the theme.
send_raw one '\033[?997;1n'
wait_for_output dark theme || invalid 'a typed dark report did not set the theme'
send_raw one '\033[?997;2n'
wait_for_output light theme || invalid 'a typed light report did not set the theme'

send_raw one '\033[200~\033[?997;1n\033[201~z'
wait_until recorded_has pane z || fail "the pane did not read the key after the paste: $(shown pane)"
sleep 0.5
[ "$(theme)" = light ] ||
    fail "the pasted report set the theme to $(theme); the pane read $(shown pane)"
pass "the theme stayed light; the pane read $(shown pane)"
