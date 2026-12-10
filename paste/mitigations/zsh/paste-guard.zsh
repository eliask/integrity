# Source at the end of ~/.zshrc. Keeps NOFLSH on at the prompt and drains
# pending input after an interrupt, quit or suspend status, until 100 ms of quiet
# or a 2-second limit.
[[ -o interactive && -t 0 ]] || return 0
[[ -z ${__paste_guard_saved-} ]] || return 0

__paste_guard_drain() {
  [[ $__paste_guard_statuses == *" $? "* ]] || return 0
  emulate -L zsh
  local settings input count total=0 wait=0 limit=
  local -F SECONDS remaining
  settings=$(stty -g) || return 0
  # Read partial lines without delivering any further terminal signals.
  {
    stty -icanon -isig min 0 time 0 || return 0
    SECONDS=0
    while :; do
      remaining=$((2 - SECONDS))
      if (( remaining <= wait )); then
        limit=' (2-second limit reached)'
        (( remaining > 0 )) || break
        wait=$remaining
      fi
      sysread -s 65536 -t "$wait" -c count input || break
      total=$((total + count))
      wait=0.1
    done
  } always {
    stty "$settings" || :
  }
  if (( total )) || [[ -n $limit ]]; then
    printf 'paste-guard: discarded %d bytes of terminal input%s\n' "$total" "$limit" >&2
  fi
}

__paste_guard_noflsh() { stty noflsh }
__paste_guard_restore() { stty $__paste_guard_saved }

() {
  emulate -L zsh
  # A frozen tty makes zsh undo each stty when it exits.
  if [[ $(ttyctl) == 'tty is frozen' ]]; then
    print -u2 "paste-guard: the tty is frozen (ttyctl -f), so stty cannot set NOFLSH; not installed"
    return 1
  fi

  local IFS=$' \t\n' settings saved
  local -a words
  if ! settings=$(stty -a); then
    print -u2 "paste-guard: 'stty -a' failed; not installed"
    return 1
  fi
  words=( ${=settings} )
  if (( ${words[(Ie)noflsh]} )); then
    saved=noflsh
  elif (( ${words[(Ie)-noflsh]} )); then
    saved=-noflsh
  else
    print -u2 "paste-guard: found no noflsh or -noflsh word in 'stty -a' output; not installed"
    return 1
  fi

  if ! zmodload -F zsh/system +b:sysread 2>/dev/null; then
    print -u2 "paste-guard: needs zsh/system with sysread; not installed"
    return 1
  fi

  local signal number statuses=' '
  for signal in INT QUIT TSTP; do
    number=$(kill -l "$signal")
    statuses+="$((128 + number)) "
  done
  typeset -g __paste_guard_saved=$saved __paste_guard_statuses=$statuses

  precmd_functions=(__paste_guard_drain ${precmd_functions:#__paste_guard_drain})
  precmd_functions=(${precmd_functions:#__paste_guard_noflsh} __paste_guard_noflsh)
  preexec_functions=(${preexec_functions:#__paste_guard_restore} __paste_guard_restore)
  zshexit_functions=(${zshexit_functions:#__paste_guard_restore} __paste_guard_restore)
}
