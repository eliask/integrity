# Readline and Bash: keep the paste opener queued during editing

A pasted interrupt, quit or suspend character can make the kernel terminal device discard the opening paste marker before Readline, Bash’s line editor, reads it. Later lines can then run as commands. Set `NOFLSH` in Readline’s temporary terminal settings so queued input survives the signal while Readline is editing. [Bash results][bash-evidence] · [POSIX terminal interface][posix]

## Change Readline’s terminal setup

Set the flag in `prepare_terminal_settings()` in `rltty.c` and restore the saved settings in `rl_deprep_terminal()` when editing ends. Ctrl+C still delivers the signal, but queued keystrokes survive it and less pending output is discarded. [Terminal setup][rl-tty] · [Restoration][rl-restore] · [Signal handling][rl-signals]

This change is built and measured as [readline-noflsh.patch](../evidence/readline-noflsh/readline-noflsh.patch). With bracketed paste on, its `rltty.c` commit cut the test pastes whose later line ran before Enter from 481 of 720 to none on Bash 5.3. Readline devel also needs the patch’s `input.c` commit, which keeps a character read together with a signal across Bash’s longjmp; without it, devel loses the paste’s ESC. With both commits, devel went from 560 of 720 to 100. [Patch results and two stock bugs](../evidence/2026-12-22-readline-noflsh.md)

Three gaps remain:
- the 100 on devel had `^C` in a later write or deep in a large paste, where a devel bug can abandon a paste Readline is already reading, so the rest runs as typed input; on OpenBSD 7.7, Bash 5.3 abandons it the same way;
- on patched Bash 5.3, pressing Enter on a paste that contained `^C` still runs its first line without its first character, through a separate Bash bug;
- a paste into a running program such as `cat` is not covered, since commands keep the user’s settings.

One command checks a Bash build for the first two gaps and six related properties. [Check a Readline or Bash build](../tests/README.md#check-a-readline-or-bash-build)

tcsh’s `setty` already lets users keep queued input on a signal during editing while retaining separate settings for command execution. [Paste safety history](../docs/prior-art.md#timeline)

Readline treats a bracketed paste as one string once it reads the opening marker. In Bash 5.3.9, a later line ran in 5/5 bracketed pastes per control (`^C`, `^\`, `^Z`), and in 0/5 per control with `stty noflsh`. [Readline manual][rl-paste] · [Kernel queue flush][linux-flush] · [Bash results][bash-evidence]

## Use the local Bash guard

Source `paste-guard.bash` to keep `NOFLSH` on until Bash exits. As Bash returns to the prompt after an interrupt, quit or suspend status, the guard discards pending input with the builtin `read`. Delayed input can still reach Bash after the drain returns. [Install the Bash guard][bash-guard] · [Builtin drain measurements][default]

[rl-paste]: https://github.com/gnu-mirror-unofficial/readline/blob/5263c0d88064fda96292335d12eec1733f91cdc9/doc/rluser.texi#L543-L550
[rl-tty]: https://github.com/gnu-mirror-unofficial/readline/blob/5263c0d88064fda96292335d12eec1733f91cdc9/rltty.c#L503-L579
[rl-restore]: https://github.com/gnu-mirror-unofficial/readline/blob/5263c0d88064fda96292335d12eec1733f91cdc9/rltty.c#L680-L712
[rl-signals]: https://github.com/gnu-mirror-unofficial/readline/blob/5263c0d88064fda96292335d12eec1733f91cdc9/doc/rltech.texi#L1616-L1635
[posix]: https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html
[linux-flush]: https://github.com/torvalds/linux/blob/7d0a66e4bb9081d75c82ec4957c50034cb0ea449/drivers/tty/n_tty.c#L1051-L1107
[bash-evidence]: ../evidence/2026-12-10-guards.md#which-control-characters-run-the-later-line
[bash-guard]: ../mitigations/bash/README.md
[default]: ../evidence/2026-12-10-default-guard.md#builtin-drains-compared-with-a-timed-cat
