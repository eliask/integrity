#!/bin/sh

# A paste into a text prompt is text up to the first control character. The
# paste is abc, C-u and def; typed, C-u erases abc.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" pane

prompt()
{
	$INNER set -gu @sub || invalid 'set failed'
	$INNER command-prompt -b -t "$CLIENT" -p 'Cmd>' 'set -ag @sub "[%%]"' ||
	    invalid 'command-prompt failed'
	wait_for_text 'Cmd>' $OUTER capture-pane -p -t one || invalid 'no prompt'
}

submitted()
{
	[ -n "$($INNER show -gqv @sub)" ]
}

# Control: typed, C-u erases the text before it.
prompt
send_raw one 'abc\025def\r'
wait_until submitted && option_is @sub '[def]' ||
    invalid "typed abc C-u def gave $($INNER show -gqv @sub)"

prompt
send_raw one '\033[200~abc\025def\033[201~'
barrier
send_raw one '\r'
wait_until submitted ||
    fail "a typed Enter after the paste submitted nothing; the pane read $(shown pane)"
option_is @sub '[abc]' ||
    fail "the prompt submitted $($INNER show -gqv @sub); the pane read $(shown pane)"
pass 'the prompt took abc'
