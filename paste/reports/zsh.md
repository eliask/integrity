# zsh: keep the paste opener queued during editing

A pasted `^C` can make the kernel terminal device discard the opening paste marker before ZLE, zsh’s line editor, reads it. Later lines can then run as commands. Set `NOFLSH` in ZLE’s temporary terminal settings so an interrupt leaves queued input intact during editing. [zsh results][zsh-evidence] · [POSIX terminal interface][posix]

## Change ZLE’s terminal setup

In `zsetterm()` in `Src/Zle/zle_main.c`, set the flag in `ti.tio.c_lflag`, the edit-mode copy of the shell’s terminal flags. As `zleread()` exits, `trashzle()` reapplies the saved `shttyinfo` settings. Keep the edit confined to the copy and check that ZLE handles an interrupted read while collecting a paste. [Edit-mode setup][zle-tty] · [Editor exit][zle-exit] · [Restoration][zle-restore] · [Interrupted read][zle-read] · [Paste collector][zle-paste]

tcsh’s `setty` already exposes separate queue-flush settings for editing and command execution. [Paste safety history](../docs/prior-art.md#timeline)

Changing signal handling inside the paste widget comes too late if the terminal has already discarded the opener. At a zsh 5.9 prompt, a later line ran in 5/5 bracketed pastes with `^C` and in 0/5 with `stty noflsh`. ZLE disables the quit and suspend characters while editing. With ordinary settings `^\` and `^Z` each gave 0/5. [Terminal setup][zle-tty] · [zsh results][zsh-evidence] · [zsh-workers discussion][workers-35393]

## Use the local zsh guard

The local guard sets `NOFLSH` at the prompt and restores the previous setting before commands, which reduced misses in pastes containing two controls when the original setting was off but left a gap as the shell took back the terminal. [Install the zsh guard][zsh-guard] · [Command-end and handoff results][default] · [Two-control results][two-controls]

[zle-tty]: https://github.com/zsh-users/zsh/blob/zsh-5.9/Src/Zle/zle_main.c#L198-L270
[zle-exit]: https://github.com/zsh-users/zsh/blob/zsh-5.9/Src/Zle/zle_main.c#L1299-L1314
[zle-restore]: https://github.com/zsh-users/zsh/blob/zsh-5.9/Src/Zle/zle_main.c#L1958-L1988
[zle-read]: https://github.com/zsh-users/zsh/blob/232f9e5ff52b0fc175325b45876c1272c4cb53a9/Src/Zle/zle_main.c#L880-L923
[zle-paste]: https://github.com/zsh-users/zsh/blob/232f9e5ff52b0fc175325b45876c1272c4cb53a9/Src/Zle/zle_misc.c#L798-L824
[posix]: https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html
[workers-35393]: https://zsh.org/mla/workers/2015/msg01317.html
[zsh-evidence]: ../evidence/2026-12-10-guards.md#which-control-characters-run-the-later-line
[zsh-guard]: ../mitigations/zsh/README.md
[default]: ../evidence/2026-12-10-default-guard.md#command-end
[two-controls]: ../evidence/2026-12-10-default-guard.md#short-pastes-and-two-controls
