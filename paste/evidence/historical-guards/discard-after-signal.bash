# discard-after-signal.bash - experimental and opt-in. Source it at the end of ~/.bashrc;
# needs bash 5.1 or newer and perl. It works with or without paste-guard.bash.
# When a command ends with status 128 plus this host's INT, QUIT or TSTP signal number, this
# discards all input queued on the terminal (tcflush with TCIFLUSH) before Bash reads its next
# line, so the rest of a paste that interrupted, quit or stopped a program does not run as
# commands. It is a heuristic: it also discards real typeahead, misses input that arrives after
# it runs, and runs after any command that exits with one of those statuses. If a precondition
# fails, it prints one line, installs nothing and returns 1. Sourcing it again does not add a
# second hook.
[[ $- == *i* && -t 0 ]] || return 0

__discard_after_signal() {
  [[ $__discard_after_signal_statuses == *" $? "* ]] || return 0
  perl -MPOSIX=tcflush,TCIFLUSH -e 'tcflush(0, TCIFLUSH) or die "discard-after-signal: tcflush: $!\n"'
}

__discard_after_signal_install() {
  if (( BASH_VERSINFO[0] < 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] < 1) )); then
    echo "discard-after-signal: needs bash 5.1 or newer (array PROMPT_COMMAND); not installed" >&2
    return 1
  fi
  if ! perl -MPOSIX=tcflush,TCIFLUSH -e 1 2>/dev/null; then
    echo "discard-after-signal: needs perl with its POSIX module; not installed" >&2
    return 1
  fi

  local signal statuses=' '
  for signal in INT QUIT TSTP; do
    statuses+="$(( 128 + $(kill -l "$signal") )) "
  done
  local hook hooks=(__discard_after_signal)
  for hook in "${PROMPT_COMMAND[@]}"; do
    [[ $hook == __discard_after_signal ]] || hooks+=("$hook")
  done

  __discard_after_signal_statuses=$statuses
  PROMPT_COMMAND=("${hooks[@]}")
}

# `source` returns 1 if the installer refused, so `source discard-after-signal.bash || ...` can tell.
if __discard_after_signal_install; then
  unset -f __discard_after_signal_install
else
  unset -f __discard_after_signal_install
  return 1
fi
