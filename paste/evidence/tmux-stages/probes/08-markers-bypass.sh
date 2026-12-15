#!/bin/sh

# The paste markers bypass key bindings: neither the Any binding nor
# user-keys defined as the marker sequences run for a paste.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader pane 'raw -echo' 1)"
$INNER set -s 'user-keys[0]' "$(printf '\033[200~')" || invalid 'set failed'
$INNER set -s 'user-keys[1]' "$(printf '\033[201~')" || invalid 'set failed'
$INNER bind -n User0 set -ag @hit S || invalid 'bind failed'
$INNER bind -n User1 set -ag @hit E || invalid 'bind failed'
$INNER bind -n Any set -ag @hit A || invalid 'bind failed'
attach_outer one
wait_ready "$PANE" pane

# Control: a typed key with no binding of its own runs the Any binding.
send_raw one k
wait_until option_is @hit A || invalid 'a typed key did not run the Any binding'
$INNER set -gu @hit || invalid 'set failed'

send_raw one '\033[200~x\033[201~'
barrier
hit=$($INNER show -gqv @hit)
[ -z "$hit" ] ||
    fail "bindings ran for the paste (A=Any, S=User0, E=User1): $hit; the pane read $(shown pane)"
recorded_is pane '\033[200~x\033[201~' ||
    fail "no binding ran, but the pane read $(shown pane)"
pass "no binding ran; the pane read $(shown pane)"
