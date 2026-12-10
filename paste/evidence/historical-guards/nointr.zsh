# nointr.zsh - candidate measured in evidence/2026-12-10-races.md; not a mitigation file.
# Undefines intr, quit and susp while zsh waits at the prompt, as ble.sh does, so a pasted ^C
# raises no signal there; restores the saved characters before each command (preexec) and on
# exit. NOINTR_BIND=break binds ^C to send-break in the emacs and viins keymaps.
[[ -o interactive && -t 0 ]] || return 0

typeset -ga __nointr_saved
() {
  emulate -L zsh
  local IFS=$' \t\n' name value
  local -a words
  integer i
  words=( $(stty -a) )
  for name in intr quit susp; do
    i=${words[(ie)$name]}
    if (( i > $#words - 2 )) || [[ ${words[i+1]} != = ]]; then
      print -u2 "nointr: no $name in stty -a; not installed"
      return 1
    fi
    value=${words[i+2]%;}
    [[ $value == '<undef>' ]] && value=undef
    __nointr_saved+=($name $value)
  done
  __nointr_off() { stty intr undef quit undef susp undef }
  __nointr_on() { stty $__nointr_saved }
  precmd_functions+=(__nointr_off)
  preexec_functions+=(__nointr_on)
  zshexit_functions+=(__nointr_on)
  if [[ $NOINTR_BIND == break ]]; then
    bindkey -M emacs '^C' send-break
    bindkey -M viins '^C' send-break
  fi
}
