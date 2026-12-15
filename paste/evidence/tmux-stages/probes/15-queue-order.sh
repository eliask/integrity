#!/bin/sh

# Typed keys and pasted text keep their order while wait-for blocks the
# command queue. A paste arrives while nothing can take it; then a popup
# opens and a key is typed. The popup must read the paste before the key.
# Derived from paste-wait-popup.sh.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner 'sleep 300'
attach_outer one
$INNER bind -n F1 set -g @waiting yes '\;' wait-for gate '\;' \
    set -g @released yes || invalid 'bind failed'
send_raw one '\033OP'
wait_until option_is @waiting yes || invalid 'F1 did not block the queue'

# The theme report shows the client has read the paste.
send_raw one '\033[200~xyz\033[201~\033[?997;1n'
wait_for_output dark $INNER display -p -c "$CLIENT" '#{client_theme}' ||
    invalid 'the client did not read the paste'

$INNER display-popup -E -c "$CLIENT" -w 60 -h 6 \
    "echo ready; IFS= read -r line; printf %s \"\$line\" >$D/line" &
popup=$!
wait_for_text ready $OUTER capture-pane -p -t one || invalid 'no popup'
send_raw one 'd'
send_raw one '\r'
wait_for_exit "$popup"
line=$(cat "$D/line" 2>/dev/null)
$INNER wait-for -S gate
case $line in
*d*) ;;
*) invalid "the popup did not read the typed key: '$line'" ;;
esac
[ "$line" = xyzd ] || fail "the popup read '$line', expected 'xyzd'"
pass "the popup read '$line'"
