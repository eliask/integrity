#!/bin/sh

# Ordinary text, multi-line and UTF-8 pastes arrive intact, with markers for
# a pane that enabled bracketed paste and without them for one that did not.

. ./regress-common.inc
. "${0%/*}/probe-common.inc"

start_inner "$(reader marked 'raw -echo' 1)"
attach_outer one
wait_ready "$PANE" marked

text='hello world'
lines='line1\rline2\rline3'
utf8='a\tb ăπ€😀'
send_raw one "\\033[200~$text\\033[201~"
send_raw one "\\033[200~$lines\\033[201~"
send_raw one "\\033[200~$utf8\\033[201~"
# Control: a typed key after the pastes reaches the reader.
send_raw one q
wait_until recorded_has marked q || invalid "a typed key did not arrive: $(shown marked)"
recorded_is marked "\\033[200~$text\\033[201~\\033[200~$lines\\033[201~\\033[200~$utf8\\033[201~q" ||
    fail "the marked pane read $(shown marked)"

$INNER respawn-pane -k -t "$PANE" "$(reader plain 'raw -echo')" ||
    invalid 'respawn failed'
wait_ready "$PANE" plain
send_raw one "\\033[200~$text\\033[201~"
send_raw one "\\033[200~$utf8\\033[201~"
send_raw one q
wait_until recorded_has plain q || invalid "a typed key did not arrive: $(shown plain)"
recorded_is plain "$text${utf8}q" || fail "the unmarked pane read $(shown plain)"
pass 'both panes read the pastes intact'
