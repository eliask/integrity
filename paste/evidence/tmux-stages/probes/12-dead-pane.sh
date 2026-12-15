#!/bin/sh

# A paste does not close or respawn a dead pane kept by remain-on-exit key,
# which any typed key closes.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner 'sleep 300'
$INNER set -g remain-on-exit key || invalid 'remain-on-exit key is not supported'
attach_outer one

dead_pane()
{
	DEAD=$($INNER splitw -t inner -P -F '#{pane_id}' 'exit 0') ||
	    invalid 'split failed'
	wait_until pane_dead "$DEAD" || invalid 'the pane did not exit'
}

gone()
{
	! $INNER list-panes -a -F "#{pane_id}" | grep -qx -- "$1"
}

# Control: a typed key closes the dead pane.
dead_pane
send_raw one k
wait_until gone "$DEAD" || invalid 'a typed key did not close the dead pane'

dead_pane
pid=$($INNER display -pt "$DEAD" '#{pane_pid}')
send_raw one '\033[200~x\033[201~'
barrier
gone "$DEAD" && fail 'the paste closed the dead pane'
pane_dead "$DEAD" || fail 'the paste respawned the dead pane'
[ "$($INNER display -pt "$DEAD" '#{pane_pid}')" = "$pid" ] ||
    fail 'the dead pane has a new process'
pass 'the dead pane stayed dead'
