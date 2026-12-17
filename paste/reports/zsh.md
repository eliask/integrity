# zsh: a pasted Ctrl+C can discard the paste opener before ZLE reads it

A pasted `^C` can make the kernel terminal device discard the opening paste marker before ZLE, zsh’s line editor, reads it. Later lines can then run as commands. Setting `NOFLSH` in ZLE’s editing settings stopped this in the prompt cases tested, including pastes split across two writes, and commands still discarded a line typed ahead of `^C`. It also changes what `^C` does to a line typed ahead while ZLE runs widgets, completion functions and hooks, so it is not proposed unconditionally. Shared with the zsh maintainers in December 2026. One considered the trade-off already known; another asked to continue the discussion on zsh-workers, with the `zle -I` leak as a separate report. [Patched zsh results][noflsh] · [POSIX terminal interface][posix]

## Change ZLE’s terminal setup

In `zsetterm()` in `Src/Zle/zle_main.c`, set the flag in `ti.tio.c_lflag`, the edit-mode copy of the shell’s terminal flags, next to the `FLOW_CONTROL` handling. zsh puts its saved `shttyinfo` settings back before each command. The command-line read passes `ZLRF_NOSETTY`, so `trashzle()` leaves the editing settings in place, and `hend()` applies `shttyinfo` once the whole command has been read. If an interrupt arrives while ZLE is collecting a paste, ZLE reads the paste to its end marker and drops the line. [Edit-mode setup][zle-tty] · [Command-line read][zle-read-line] · [Restoration][zle-restore] · [The patch][noflsh-patch]

tcsh’s `setty` already exposes separate queue-flush settings for editing and command execution. [Paste safety history](../docs/prior-art.md#timeline)

Changing signal handling inside the paste widget comes too late if the terminal has already discarded the opener. At a zsh 5.9 prompt, a later line ran in 5/5 bracketed pastes with `^C` and in 0/5 with `stty noflsh`. ZLE disables the quit and suspend characters while editing. With ordinary settings `^\` and `^Z` each gave 0/5. [Terminal setup][zle-tty] · [zsh results][zsh-evidence] · [zsh-workers discussion][workers-35393]

Pasting with the terminal's own shortcut into a stock zsh 5.9 prompt reproduced it: the later line ran in 20/20 WezTerm, 20/20 kitty and 16/20 st trials with a 33-byte paste, and in 0/20 with `stty noflsh`. [Real-terminal results][real-terminal]

## What the change leaves open

- **Fix the `zle -I` leak first.** A widget can call `zle -I` after `zle -M` or after a warning. ZLE's settings then stay in `shttyinfo` for every later command. zsh 5.9 and master both lose `^Z` and `^\` that way. With `NOFLSH` in the copy, later commands would also keep a line typed ahead of `^C`, which then runs. On master, testing `!fetchttyinfo` instead of `!wastrashed` in `bin_zle_invalidate()` fixed it in 20 of 20 trials and passed `make check`. Restoring whenever `ZLRF_NOSETTY` is set also closes it but undoes `stty` changes between two `zle -I` calls. [Leak and fix results][master-leak] · [Leak on 5.9][noflsh-command] · [`bin_zle_invalidate()`][zle-invalidate]
- **Decide what `^C` does to typed-ahead input while ZLE runs code.** Widgets, completion functions, hooks and `sched` events run with ZLE's settings. Today the kernel discards a line typed ahead of `^C`; with `NOFLSH`, it survives and runs when ZLE next reads input. A prototype on master has ZLE discard pending input itself after an interrupt, through the end of any paste it opens. It removed the typed-ahead lines and kept the paste protection in the cases measured. It leaves a paste tail that arrives later than `KEYTIMEOUT` running, drops keys typed just after `^C`, and does not cover some prompts. [Prototype results][master-scan] · [Results while ZLE runs code][noflsh-inside]
- **`NOFLSH` stops the discard, not the signal.** The terminal device still turns `^C` into a signal before ZLE reads it, so `ESC [ ^C 201~` inside a paste still ends the paste early. `^S` and `^Q` are removed the same way unless `FLOW_CONTROL` is unset. [Removed-byte results][noflsh-removed]

## Use the local zsh guard

The local guard sets `NOFLSH` at the prompt and restores the previous setting before commands, which reduced misses in pastes containing two controls when the original setting was off but left a gap as the shell took back the terminal. [Install the zsh guard][zsh-guard] · [Command-end and handoff results][default] · [Two-control results][two-controls]

[zle-tty]: https://github.com/zsh-users/zsh/blob/zsh-5.9/Src/Zle/zle_main.c#L209-L335
[zle-read-line]: https://github.com/zsh-users/zsh/blob/zsh-5.9/Src/input.c#L411-L426
[zle-restore]: https://github.com/zsh-users/zsh/blob/zsh-5.9/Src/hist.c#L1460-L1479
[zle-invalidate]: https://github.com/zsh-users/zsh/blob/zsh-5.9/Src/Zle/zle_thingy.c#L818-L853
[posix]: https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html
[workers-35393]: https://zsh.org/mla/workers/2015/msg01317.html
[noflsh]: ../evidence/2026-12-16-zle-noflsh.md
[real-terminal]: ../evidence/2026-12-17-real-terminal-zsh.md
[master-leak]: ../evidence/2026-12-17-zle-master.md#a-terminal-settings-leaked-by-a-widget
[master-scan]: ../evidence/2026-12-17-zle-master.md#b-typed-ahead-input-after-an-interrupt
[noflsh-patch]: ../evidence/2026-12-16-zle-noflsh.md#the-change
[noflsh-command]: ../evidence/2026-12-16-zle-noflsh.md#during-a-command
[noflsh-inside]: ../evidence/2026-12-16-zle-noflsh.md#while-zle-runs-code
[noflsh-removed]: ../evidence/2026-12-16-zle-noflsh.md#bytes-the-terminal-removes
[zsh-evidence]: ../evidence/2026-12-10-guards.md#which-control-characters-run-the-later-line
[zsh-guard]: ../mitigations/zsh/README.md
[default]: ../evidence/2026-12-10-default-guard.md#command-end
[two-controls]: ../evidence/2026-12-10-default-guard.md#short-pastes-and-two-controls
