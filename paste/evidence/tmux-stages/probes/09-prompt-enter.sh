#!/bin/sh

# A pasted Enter does not submit the command prompt. The paste holds abc,
# Enter and def; a typed Z and Enter follow. Only a submission ending in Z
# shows that the typed Enter, not the pasted one, submitted the prompt.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" pane

$INNER command-prompt -b -t "$CLIENT" -p 'Cmd>' 'set -ag @sub "[%%]"' ||
    invalid 'command-prompt failed'
wait_for_text 'Cmd>' $OUTER capture-pane -p -t one || invalid 'no prompt'
send_raw one '\033[200~abc\rdef\033[201~'
send_raw one 'Z\r'

z_arrived()
{
	case $($INNER show -gqv @sub) in
	*Z*) return 0 ;;
	esac
	recorded_has pane Z
}
wait_until z_arrived
sub=$($INNER show -gqv @sub)
[ -n "$sub" ] || invalid "nothing submitted the prompt; the pane read $(shown pane)"
case $sub in
\[*Z\])
	case ${sub#?} in
	*\[*) ;;
	*) pass "only the typed Enter submitted: $sub" ;;
	esac
	;;
esac
fail "the pasted Enter submitted the prompt: $sub; the pane read $(shown pane)"
