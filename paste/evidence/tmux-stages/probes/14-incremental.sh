#!/bin/sh

# An incremental prompt takes a paste as one edit: its template runs once for
# the paste, then once for a typed d.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" pane

value()
{
	$INNER show -gv @inc
}

$INNER command-prompt -i -t "$CLIENT" -p 'Inc>' 'set -ag @inc "%%"' ||
    invalid 'command-prompt failed'
wait_for_output = value || invalid 'the prompt did not run its template on opening'
send_raw one '\033[200~abc\033[201~'
send_raw one d
ends_d()
{
	case $(value) in
	*d) return 0 ;;
	esac
	return 1
}
wait_until ends_d ||
    invalid "a typed d did not run the template: $(value); the pane read $(shown pane)"
send_raw one '\033'
[ "$(value)" = '==abc=abcd' ] ||
    fail "the template ran as $(value), expected ==abc=abcd"
pass 'the template ran once for the paste: ==abc=abcd'
