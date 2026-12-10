# Source at the end of ~/.bashrc. Keeps NOFLSH on until Bash exits and drains
# pending input after an interrupt, quit or suspend status, until 100 ms of quiet
# or a 2-second limit.
[[ $- == *i* && -t 0 ]] || return 0
[[ -z ${__paste_guard_saved-} ]] || return 0

__paste_guard_drain() {
  [[ $__paste_guard_statuses == *" $? "* ]] || return 0
  (
    trap '' INT QUIT TSTP
    local LC_ALL=C IFS= chunk timeout=0.01 total=0 quiet=0 limit=
    local started=${EPOCHREALTIME/./}
    # Poll in short blocks to restart the quiet period even when a read times out
    # with a partial block. A successful short read consumed a NUL delimiter.
    while :; do
      if (( ${EPOCHREALTIME/./} - started >= 2000000 )); then
        limit=' (2-second limit reached)'
        break
      fi
      if builtin read -r -s -d '' -n 4096 -t "$timeout" chunk; then
        total=$((total + ${#chunk} + (${#chunk} < 4096)))
      elif [[ -n $chunk ]]; then
        total=$((total + ${#chunk}))
      elif (( total == 0 || ++quiet == 20 )); then
        break
      else
        continue
      fi
      quiet=0 timeout=0.005
    done
    if (( total )) || [[ -n $limit ]]; then
      printf 'paste-guard: discarded %d bytes of terminal input%s\n' "$total" "$limit" >&2
    fi
  ) || :
}

# Keeps $? for an EXIT trap that was already set. The trap calls it as
# "__paste_guard_restore && :" so that a nonzero status does not run the ERR trap again.
__paste_guard_restore() {
  local status=$?
  stty "$__paste_guard_saved"
  return "$status"
}

__paste_guard_install() {
  if (( BASH_VERSINFO[0] < 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] < 1) )); then
    echo "paste-guard: needs bash 5.1 or newer (array PROMPT_COMMAND); not installed" >&2
    return 1
  fi
  if ! shopt -q promptvars; then
    echo "paste-guard: needs 'shopt -s promptvars'; not installed" >&2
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

  local signal status statuses=' ' hook hooks=(__paste_guard_drain) exit_trap newline=$'\n'
  for signal in INT QUIT TSTP; do
    status=$(kill -l "$signal")
    statuses+="$((128 + status)) "
  done
  for hook in "${PROMPT_COMMAND[@]}"; do
    [[ $hook == __paste_guard_drain ]] || hooks+=("$hook")
  done
  exit_trap=$(trap -p EXIT)

  if ! stty noflsh; then
    echo "paste-guard: could not set NOFLSH; not installed" >&2
    return 1
  fi
  __paste_guard_saved=$saved
  __paste_guard_statuses=$statuses
  PROMPT_COMMAND=("${hooks[@]}")
  eval "set -- $exit_trap"
  trap -- "__paste_guard_restore && :${3:+$newline$3}" EXIT
}

# `source` returns 1 if the installer refused, so `source paste-guard.bash || ...` can tell.
if __paste_guard_install; then
  unset -f __paste_guard_install
else
  unset -f __paste_guard_install
  return 1
fi
