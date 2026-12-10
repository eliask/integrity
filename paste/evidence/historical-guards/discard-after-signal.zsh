# discard-after-signal.zsh - experimental and opt-in. Source it at the end of ~/.zshrc; needs
# perl. It works with or without paste-guard.zsh.
# When a command ends with status 128 plus this host's INT, QUIT or TSTP signal number, this
# discards all input queued on the terminal (tcflush with TCIFLUSH) before ZLE reads its next
# line, so the rest of a paste that interrupted, quit or stopped a program does not run as
# commands. It is a heuristic: it also discards real typeahead, misses input that arrives after
# it runs, and runs after any command that exits with one of those statuses. If a precondition
# fails, it prints one line, installs nothing and returns 1. Sourcing it again does not add a
# second hook.
[[ -o interactive && -t 0 ]] || return 0

__discard_after_signal() {
  [[ $__discard_after_signal_statuses == *" $? "* ]] || return 0
  perl -MPOSIX=tcflush,TCIFLUSH -e 'tcflush(0, TCIFLUSH) or die "discard-after-signal: tcflush: $!\n"'
}

() {
  emulate -L zsh
  if ! perl -MPOSIX=tcflush,TCIFLUSH -e 1 2>/dev/null; then
    print -u2 "discard-after-signal: needs perl with its POSIX module; not installed"
    return 1
  fi

  local signal statuses=' '
  for signal in INT QUIT TSTP; do
    statuses+="$(( 128 + $(kill -l $signal) )) "
  done
  typeset -g __discard_after_signal_statuses=$statuses

  precmd_functions=(__discard_after_signal ${precmd_functions:#__discard_after_signal})
}
