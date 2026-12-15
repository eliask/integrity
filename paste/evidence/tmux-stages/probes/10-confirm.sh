#!/bin/sh

# Pasted text does not answer confirm-before.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" pane

confirm()
{
	$INNER confirm-before -b -t "$CLIENT" -p 'Sure?' \
	    'set -g @confirmed yes' || invalid 'confirm-before failed'
	wait_for_text 'Sure?' $OUTER capture-pane -p -t one || invalid 'no prompt'
}

prompt_closed()
{
	! $OUTER capture-pane -p -t one | grep -q 'Sure?'
}

# Control: a typed y answers yes.
confirm
send_raw one y
wait_until option_is @confirmed yes || invalid 'a typed y did not confirm'
wait_until prompt_closed || invalid 'the prompt stayed open after y'
$INNER set -gu @confirmed || invalid 'set failed'

confirm
send_raw one '\033[200~y\033[201~'
barrier
option_is @confirmed yes && fail "the pasted y confirmed; the pane read $(shown pane)"
prompt_closed && fail "the paste closed the prompt without confirming; the pane read $(shown pane)"
send_raw one n
wait_until prompt_closed || invalid 'a typed n did not close the prompt'
barrier
option_is @confirmed '' || fail 'the command ran after a typed n'
pass "the paste left the prompt open for a typed answer; the pane read $(shown pane)"
