# paste-guard.zsh - experimental. Source it at the end of ~/.zshrc.
# A ^C inside a paste makes the tty send SIGINT and, unless NOFLSH is set, discard the input it
# has queued, which can include the paste's opening marker; ZLE then reads the rest of the
# paste as typed lines and runs them. This sets NOFLSH while zsh waits at the prompt, and
# restores the setting you had when this file was sourced while commands run and when zsh
# exits. It changes no shell options. If a precondition fails, it prints one line, installs
# nothing and returns 1. Sourcing it again replaces its hooks instead of adding more.
[[ -o interactive && -t 0 ]] || return 0

__paste_guard_noflsh() { stty noflsh }
__paste_guard_restore() { stty $__paste_guard_saved }

() {
  emulate -L zsh
  # A frozen tty makes zsh undo each stty when it exits.
  if [[ $(ttyctl) == 'tty is frozen' ]]; then
    print -u2 "paste-guard: the tty is frozen (ttyctl -f), so stty cannot set NOFLSH; not installed"
    return 1
  fi

  local IFS=$' \t\n' saved
  local -a words
  words=( $(stty -a) )
  if (( ${words[(Ie)noflsh]} )); then
    saved=noflsh
  elif (( ${words[(Ie)-noflsh]} )); then
    saved=-noflsh
  else
    print -u2 "paste-guard: found no noflsh or -noflsh word in 'stty -a' output; not installed"
    return 1
  fi
  typeset -g __paste_guard_saved=$saved

  precmd_functions=(${precmd_functions:#__paste_guard_noflsh} __paste_guard_noflsh)
  preexec_functions=(${preexec_functions:#__paste_guard_restore} __paste_guard_restore)
  zshexit_functions=(${zshexit_functions:#__paste_guard_restore} __paste_guard_restore)
}
