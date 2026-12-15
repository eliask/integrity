#!/bin/sh

# Pasted text does not select a menu item.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" pane

menu()
{
	$INNER display-menu -c "$CLIENT" -x 0 -y 0 -T Pick \
	    First a 'set -g @menu a' Second b 'set -g @menu b' &
	wait_for_text First $OUTER capture-pane -p -t one || invalid 'no menu'
}

menu_closed()
{
	! $OUTER capture-pane -p -t one | grep -q First
}

# Control: a typed b selects the second item.
menu
send_raw one b
wait_until option_is @menu b || invalid 'a typed b did not select the item'
wait_until menu_closed || invalid 'the menu stayed open after b'
$INNER set -gu @menu || invalid 'set failed'

menu
send_raw one '\033[200~a\033[201~'
barrier
menu_value=$($INNER show -gqv @menu)
[ -z "$menu_value" ] ||
    fail "the paste selected item $menu_value; the pane read $(shown pane)"
menu_closed && fail "the paste closed the menu; the pane read $(shown pane)"
send_raw one b
wait_until option_is @menu b || invalid 'a typed b did not select the item'
pass "the menu ignored the paste; the pane read $(shown pane)"
