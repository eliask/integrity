# paste-guard.bash - experimental. Source it at the end of ~/.bashrc; needs bash 5.1 or newer.
# A ^C, ^\ or ^Z inside a paste makes the tty send a signal and, unless NOFLSH is set, discard
# the input it has queued, which can include the paste's opening marker; Bash then reads the
# rest of the paste as typed lines and runs them. This sets NOFLSH while Bash waits at the
# prompt, and restores the setting you had when this file was sourced while commands run and
# when Bash exits. It changes no shell options. If a precondition fails, it prints one line,
# installs nothing and returns 1. Sourcing it again replaces its hooks instead of adding more.
[[ $- == *i* && -t 0 ]] || return 0

__paste_guard_noflsh() { stty noflsh; }

# Keeps $? for an EXIT trap that was already set. The trap calls it as
# "__paste_guard_restore && :" so that a nonzero status does not run the ERR trap again.
__paste_guard_restore() {
  local status=$?
  stty "$__paste_guard_saved"
  return "$status"
}

__paste_guard_install() {
  if (( BASH_VERSINFO[0] < 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] < 1) )); then
    echo "paste-guard: needs bash 5.1 or newer (PS0 and array PROMPT_COMMAND); not installed" >&2
    return 1
  fi
  if ! shopt -q promptvars; then
    echo "paste-guard: needs 'shopt -s promptvars' so that PS0 can restore NOFLSH; not installed" >&2
    return 1
  fi

  local IFS=$' \t\n' settings word words saved=
  if ! settings=$(stty -a); then
    echo "paste-guard: 'stty -a' failed; not installed" >&2
    return 1
  fi
  # With -d '' read splits every line; it then reaches the end without a NUL and returns 1.
  read -r -d '' -a words <<< "$settings" || :
  for word in "${words[@]}"; do
    if [[ $word == noflsh || $word == -noflsh ]]; then
      saved=$word
      break
    fi
  done
  if [[ -z $saved ]]; then
    echo "paste-guard: found no noflsh or -noflsh word in 'stty -a' output; not installed" >&2
    return 1
  fi

  # Every check has passed; only now change anything.
  local hook hooks=() exit_trap newline=$'\n'
  for hook in "${PROMPT_COMMAND[@]}"; do
    [[ $hook == __paste_guard_noflsh ]] || hooks+=("$hook")
  done
  exit_trap=$(trap -p EXIT)
  __paste_guard_saved=$saved
  PROMPT_COMMAND=("${hooks[@]}" __paste_guard_noflsh)
  [[ ${PS0-} == *'$(stty "$__paste_guard_saved")'* ]] || PS0+='$(stty "$__paste_guard_saved")'
  if [[ $exit_trap != *__paste_guard_restore* ]]; then
    eval "set -- $exit_trap"
    trap -- "__paste_guard_restore && :${3:+$newline$3}" EXIT
  fi
}

# `source` returns 1 if the installer refused, so `source paste-guard.bash || ...` can tell.
if __paste_guard_install; then
  unset -f __paste_guard_install
else
  unset -f __paste_guard_install
  return 1
fi
