# Source at the end of ~/.zshrc. Keeps NOFLSH on at the prompt and drains
# pending input after an interrupt, quit or suspend status, until 100 ms of quiet.
[[ -o interactive && -t 0 ]] || return 0
[[ -z ${__paste_guard_saved-} ]] || return 0

__paste_guard_drain() {
  [[ $__paste_guard_statuses == *" $? "* ]] || return 0
  emulate -L zsh
  local settings
  settings=$(stty -g) || return 0
  {
    stty -icanon -isig -echo min 0 time 1 || return 0
    command timeout --foreground 2 cat >/dev/null || {
      if [[ $? == 124 ]]; then
        printf "paste-guard: terminal input drain stopped after 2 seconds\n" >&2
      fi
    }
  } always {
    stty "$settings" || :
  }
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
