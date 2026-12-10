# nointr.bash - candidate measured in evidence/2026-12-10-races.md; not a mitigation file.
# Undefines intr, quit and susp while Bash waits at the prompt, as ble.sh does, so a pasted ^C,
# ^\ or ^Z raises no signal there; restores the saved characters before each command (PS0) and
# on exit. NOINTR_BIND=kill binds ^C to `kill -INT $$`, which drops the line and a PS2 command
# as the tty's ^C does; NOINTR_BIND=clear binds it to clearing the line; unset leaves it unbound.
[[ $- == *i* && -t 0 ]] || return 0

__nointr_saved=()
__nointr_read() {
  local IFS=$' \t\n' words i name value
  read -r -d '' -a words < <(stty -a)
  for name in intr quit susp; do
    for (( i = 0; i < ${#words[@]} - 2; i++ )); do
      if [[ ${words[i]} == "$name" && ${words[i+1]} == = ]]; then
        value=${words[i+2]%;}
        [[ $value == '<undef>' ]] && value=undef
        __nointr_saved+=("$name" "$value")
        continue 2
      fi
    done
    echo "nointr: no $name in stty -a; not installed" >&2
    return 1
  done
}
__nointr_off() { stty intr undef quit undef susp undef; }
__nointr_on() { stty "${__nointr_saved[@]}"; }

if __nointr_read; then
  PROMPT_COMMAND=("${PROMPT_COMMAND[@]}" __nointr_off)
  PS0+='$(__nointr_on)'
  trap '__nointr_on' EXIT
  case $NOINTR_BIND in
    kill) bind -x '"\C-c": kill -INT $$' ;;
    clear) bind -x '"\C-c": READLINE_LINE= READLINE_POINT=0' ;;
  esac
fi
