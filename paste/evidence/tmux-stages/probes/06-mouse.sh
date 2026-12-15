#!/bin/sh

# Mouse reports inside a paste do not invoke mouse handling: neither the
# binding for a press in the pane nor the one for a double click runs. tmux
# detects a double click with a timer that fires after the second press, so
# a binding can run after the paste has ended.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
$INNER set -g mouse on || invalid 'set failed'
$INNER bind -n MouseDown1Pane set -ag @mouse D || invalid 'bind failed'
$INNER bind -n DoubleClick1Pane set -ag @mouse 2 || invalid 'bind failed'
attach_outer one
wait_ready "$PANE" pane

click='\033[<0;5;3M\033[<0;5;3m'

# Control: a typed double click runs both bindings.
send_raw one "$click$click"
both_ran()
{
	case $($INNER show -gqv @mouse) in
	*D*2*) return 0 ;;
	esac
	return 1
}
wait_until both_ran ||
    invalid "a typed double click ran $($INNER show -gqv @mouse)"
$INNER set -gu @mouse || invalid 'set failed'
# Let the double-click timer of the control expire.
sleep 1

send_raw one "\\033[200~$click$click\\033[201~z"
wait_until recorded_has pane z || fail "the pane did not read the key after the paste: $(shown pane)"
sleep 1
mouse=$($INNER show -gqv @mouse)
[ -z "$mouse" ] ||
    fail "the pasted clicks ran mouse bindings (D=press, 2=double click): $mouse; the pane read $(shown pane)"
pass "no mouse binding ran; the pane read $(shown pane)"
