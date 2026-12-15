# Shared setup for the paste property probes. Source it after
# regress-common.inc, from a tmux regress directory.
#
# Each probe runs one trial in its own pair of servers: INNER is the tmux
# under test, and OUTER is the terminal its client is attached to, so that
# "$OUTER send-keys -H" writes bytes the inner client reads as terminal input.
# A probe prints one line, PASS, FAIL or INVALID with a reason, and exits 0,
# 1 or 2. INVALID means a control or a setup step failed, so the trial says
# nothing about the property.

PATH=/usr/local/bin:/usr/bin:/bin
TERM=screen
LC_ALL=C.UTF-8
export PATH TERM LC_ALL

verdict()
{
	printf '%s: %s\n' "$1" "$2"
	case $1 in
	PASS) exit 0 ;;
	FAIL) exit 1 ;;
	*) exit 2 ;;
	esac
}
pass() { verdict PASS "$*"; }
fail() { verdict FAIL "$*"; }
invalid() { verdict INVALID "$*"; }

[ -n "$TEST_TMUX" ] || invalid 'TEST_TMUX is not set'
INNER="$TEST_TMUX -LprobeI$$ -f/dev/null"
OUTER="$TEST_TMUX -LprobeO$$ -f/dev/null"
D=$(test_tmpdir) || invalid 'no temporary directory'

probe_cleanup()
{
	stop_server $OUTER
	stop_server $INNER
	rm -rf -- "$D"
}
trap probe_cleanup 0
trap 'exit 2' 1 2 15

# A pane command: apply stty SETTINGS, enable bracketed paste if BRACKET is
# set, set the pane title to ready-NAME, then record input to $D/NAME. The
# title comes after the mode change, so a ready title means tmux has seen
# both.
reader() # NAME SETTINGS [BRACKET]
{
	if [ -n "$3" ]; then
		reader_bracket='\033[?2004h'
	else
		reader_bracket=
	fi
	printf "stty %s; echo \$\$ >%s.pid; printf '%s\\\\033]2;ready-%s\\\\007'; exec cat >%s" \
	    "$2" "$D/$1" "$reader_bracket" "$1" "$D/$1"
}

# The same for a popup, which has no addressable title: print ready-NAME.
popup_reader() # NAME SETTINGS [BRACKET]
{
	if [ -n "$3" ]; then
		reader_bracket='\033[?2004h'
	else
		reader_bracket=
	fi
	printf "stty %s; echo \$\$ >%s.pid; printf '%sready-%s'; exec cat >%s" \
	    "$2" "$D/$1" "$reader_bracket" "$1" "$D/$1"
}

wait_ready() # PANE NAME
{
	wait_for_output "ready-$2" $INNER display -pt "$1" '#{pane_title}' ||
	    invalid "pane $1 did not start reader $2"
}

# A reader that inherited SIGINT, SIGQUIT or SIGTSTP as ignored could not be
# interrupted or stopped by a control character, so a pass would say
# nothing. SigIgn bit N is signal N+1: bits 1, 2 and 19.
check_signals() # NAME
{
	signals_pid=$(cat "$D/$1.pid" 2>/dev/null)
	signals_ign=$(awk '/^SigIgn:/ { print $2 }' \
	    "/proc/$signals_pid/status" 2>/dev/null)
	[ -n "$signals_pid" ] && [ -n "$signals_ign" ] ||
	    invalid "cannot read the ignored signals of reader $1"
	signals_low=${signals_ign#????????}
	[ $((0x$signals_low & 0x80006)) -eq 0 ] ||
	    invalid "reader $1 ignores SIGINT, SIGQUIT or SIGTSTP (SigIgn $signals_ign)"
}

# Start the inner server with session "inner" running COMMAND, and set
# options every probe uses. Sets PANE.
start_inner() # COMMAND
{
	PANE=$($INNER new -d -s inner -x80 -y10 -P -F '#{pane_id}' "$1") ||
	    invalid 'inner server did not start'
	$INNER set -g assume-paste-time 0 || invalid 'set failed'
	$INNER set -g display-time 10000 || invalid 'set failed'
	$INNER set -g status-keys emacs || invalid 'set failed'
}

# Attach a client to session "inner" from a new outer session NAME. Sets
# CLIENT to the client's tty, or CLIENT2 for the second client.
attach_outer() # NAME COUNT
{
	$OUTER new -d -s "$1" -x80 -y10 "$INNER attach -t inner" ||
	    invalid 'outer server did not start'
	wait_for_clients "${2:-1}" $INNER || invalid 'inner client did not attach'
	attached_tty=$($OUTER display -p -t "$1" '#{pane_tty}') ||
	    invalid 'no client tty'
	if [ "${2:-1}" = 1 ]; then
		CLIENT=$attached_tty
	else
		CLIENT2=$attached_tty
	fi
}

hex()
{
	printf '%b' "$1" | od -An -v -tx1 | tr -d ' \n'
}

# Write BYTES (printf %b notation) as terminal input for the client in
# outer session TARGET.
send_raw() # TARGET BYTES
{
	$OUTER send-keys -t "$1" -H $(printf '%b' "$2" | od -An -v -tx1) ||
	    invalid 'send-keys failed'
}

recorded()
{
	od -An -v -tx1 "$D/$1" 2>/dev/null | tr -d ' \n'
}

# Readable form of a recording for reasons: printable ASCII as itself and
# other bytes as \xHH, so a raw ^C (\x03) differs from the escaped text ^C.
shown()
{
	od -An -v -tx1 "$D/$1" 2>/dev/null | awk '
	BEGIN { for (i = 32; i < 127; i++) c[sprintf("%02x", i)] = sprintf("%c", i) }
	{ for (i = 1; i <= NF; i++) out = out (($i in c) ? c[$i] : "\\x" $i) }
	END { printf "%s", out }'
}

# Poll CONDITION until it holds or LIMIT milliseconds have passed since
# START (from now_ms). Returns the condition's status. For timing probes,
# where wait_until's count of tries would stretch with slow commands.
poll_ms() # START LIMIT CONDITION...
{
	poll_start=$1
	poll_limit=$2
	shift 2
	until "$@"; do
		[ $(($(now_ms) - poll_start)) -lt "$poll_limit" ] || return 1
		sleep 0.05
	done
}

# Store the bytes reader NAME should end up with, for has_wanted.
want() # NAME BYTES
{
	printf '%b' "$2" >"$D/$1.want"
}

# One cheap comparison per poll, so a timing probe's polling stays tight.
has_wanted() # NAME
{
	cmp -s "$D/$1" "$D/$1.want"
}

has_end() # NAME
{
	grep -qF "$(printf '\033[201~')" "$D/$1" 2>/dev/null
}

recorded_is() # NAME BYTES
{
	[ "$(recorded "$1")" = "$(hex "$2")" ]
}

recorded_has() # NAME BYTES
{
	case $(recorded "$1") in
	*"$(hex "$2")"*) return 0 ;;
	esac
	return 1
}

pane_dead() # PANE
{
	[ "$($INNER display -pt "$1" '#{pane_dead}' 2>/dev/null)" = 1 ]
}

option_is() # NAME VALUE
{
	[ "$($INNER show -gqv "$1")" = "$2" ]
}

# The client handles a theme report as soon as it reads it, even while
# earlier keys wait in the command queue, so a changed theme shows that the
# client has read everything sent before the report. The pause lets the
# queue run the keys read before it. Use only outside a paste.
barrier() # [TARGET CLIENT]
{
	barrier_target=${1:-one}
	barrier_client=${2:-$CLIENT}
	case $($INNER display -p -c "$barrier_client" '#{client_theme}') in
	dark)
		barrier_report='\033[?997;2n'
		barrier_theme=light
		;;
	*)
		barrier_report='\033[?997;1n'
		barrier_theme=dark
		;;
	esac
	send_raw "$barrier_target" "$barrier_report"
	wait_for_output "$barrier_theme" $INNER display -p -c "$barrier_client" \
	    '#{client_theme}' || invalid 'the client did not read a theme report'
	sleep 0.5
}

# Milliseconds on the boot-time clock, for timing probes. Unlike the wall
# clock it never steps, so time sync cannot distort a measurement.
now_ms()
{
	awk '{ printf "%d\n", $1 * 1000 }' /proc/uptime
}
