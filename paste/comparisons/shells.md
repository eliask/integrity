# Bash and zsh protection against pasted signal characters

Install the single-file guard for your shell. Bash keeps `NOFLSH`, the terminal setting that preserves queued input when the terminal sends a signal, on through command exit. zsh sets it at the prompt and restores your previous setting during commands. With that setting off during commands, fewer pastes with two signal characters ran a later line, and a paste could get through as zsh took the terminal back. A late part of a paste can get past either guard. The Bash guard was measured on Bash 5.3 on Linux: Bash devel and Bash 5.3 on OpenBSD abandon a paste on SIGINT even with `NOFLSH` on, and run the rest as typed commands. [Default guard results][defaults] · [Readline NOFLSH results][readline-noflsh]

- [Install the Bash guard](../mitigations/bash/README.md)
- [Install the zsh guard](../mitigations/zsh/README.md)

Wait for the prompt before typing again after Ctrl+C. Either guard can discard keystrokes while it clears pending input. [Keystrokes after Ctrl+C][typeahead] · [Larger pastes and command exit](#larger-pastes-and-command-exit)

## Larger pastes and command exit

The tables count pastes in which a later line ran without a separate press of Enter. The shell versions were Bash 5.3.9 and zsh 5.9.

The session-wide zsh variant, measured beside the shipped guard but not shipped, keeps `NOFLSH` on during commands and uses the same drain as the default.

<!-- BEGIN TABLE: timing-trials -->

| Case | Setup | Later line ran |
| --- | --- | --- |
| Paste submitted in one chunk with `^C`, at prompt or into `cat`, directly (16, 32, 64 KiB) or through tmux (16, 64 KiB) | Bash default and zsh default | Bash 6/200 overall, with all six in the tmux `cat` case at 64 KiB (6/20). zsh 0/200 overall. |
| Unmarked paste into `cat` with `^C` then `^C` or `^Z` then `^C`, at several padding lengths | Bash default, zsh default, session-wide zsh | Bash 0/160. zsh 0/320 by default and 156/320 with `NOFLSH` kept on. |
| Marked paste with `^C`, `^\` or `^Z` around command exit or as `sleep` gave up the terminal | Bash default, zsh default, session-wide zsh | Bash 0/480. zsh 539/960 by default and 0/960 with `NOFLSH` kept on. |
| Unmarked paste into `cat`, with `^C` in the first part and the next part 40 ms later, with no extra lines queued | Bash default and zsh default | Bash 20/20. zsh 19/20. |

[Default guard results][defaults]

<!-- END TABLE: timing-trials -->

<details>
<summary>Terminal settings at the Bash and zsh prompts</summary>

Readline is Bash's editor, and ZLE is zsh's. The terminal device (tty) sends signals for its assigned control characters when `ISIG` is on.

<!-- BEGIN TABLE: editor-settings -->

| Editor | Tty and paste handling while editing |
| --- | --- |
| Readline `5263c0d` | Keeps the tty’s interrupt, quit and suspend assignments and inherits `NOFLSH`. Enables tty signals in builds with Readline signal handling. [Tty setup][rl-tty] |
| zsh / ZLE `232f9e5f` | Disables the tty’s quit and suspend characters while editing. Keeps the interrupt assignment and inherits `ISIG` and `NOFLSH`. [Tty setup][zle-tty] |

<!-- END TABLE: editor-settings -->

[Line editor precedents](../docs/prior-art.md#timeline)

</details>

<details>
<summary>Short pastes at the prompt and into cat</summary>

**Short marked pastes at the prompt**

<!-- BEGIN TABLE: signal-trials -->

| Pasted character | Bash, baseline | Bash, `stty noflsh` | zsh, baseline | zsh, `stty noflsh` |
| --- | ---: | ---: | ---: | ---: |
| `^C` (U+0003, interrupt) | 20/20 | 0/20 | 20/20 | 0/20 |
| `^\` (U+001C, quit) | 20/20 | 0/20 | 0/20 | 0/20 |
| `^Z` (U+001A, suspend) | 20/20 | 0/20 | 0/20 | 0/20 |

[Baseline results][guard-record] · [Results with `stty noflsh`](../evidence/2026-12-10-guard-configurations.md#noflsh-without-the-prompt-guard)

<!-- END TABLE: signal-trials -->

Into `cat`, the pastes arrived without markers. With `stty noflsh` alone, the later line ran after the pasted control ended or stopped `cat` in 20/20 trials per shell and control. The guard counts apply separately to Ctrl+C, Ctrl+backslash and Ctrl+Z. [Configuration study][configs]

<!-- BEGIN TABLE: guard-trials -->

| Later line ran, per signal character | Runs per case | At the prompt | Into `cat` |
| --- | ---: | ---: | ---: |
| Bash guard with `read` | 20 | 0/20 | 0/20 |
| zsh guard with `sysread` | 20 | 0/20 | 0/20 |

[Default guard results](../evidence/2026-12-10-default-guard.md#short-pastes-and-two-controls)

<!-- END TABLE: guard-trials -->

</details>

## How a signal can erase the opening paste marker

Bracketed paste uses start and end markers so the editor inserts newlines without submitting commands. The kernel's terminal device (tty) handles its assigned interrupt, quit and suspend characters when signal processing (`ISIG`) is enabled. With `NOFLSH` off, a signal can clear an unread opening paste marker from the input queue. The editor then treats later pasted lines as typing. [POSIX terminal interface][posix] · [Linux queue flush][linux-flush] · [Readline paste][rl-paste] · [ZLE paste][zle-paste]

## Prompt cancellation and reentry

When `NOFLSH` was on and the editor had already read the opening marker, Bash 5.3.9 on Linux kept the paste editable after Ctrl+C. Bash devel and Bash 5.3 on OpenBSD abandon the paste on SIGINT and run the rest as typed commands ([Readline NOFLSH results][readline-noflsh]). ZLE, zsh 5.9's line editor, read to the closing marker and discarded the line. On Linux, both shells' editors handled the remaining text as part of the paste. [Split prompt results][races-prompt] · [Readline signal handling][rl-signals] · [zsh paste collector][zle-collector]

## Foreground job handoff

Bash and zsh turn off bracketed paste before running a command. The rest of a paste can reach the shell as typing when that command gives up the terminal. After an interrupt, quit or suspend status, both guards check for and drain queued input (details in the [Bash guard][bash-guard] and [zsh guard][zsh-guard] guides). [`__paste_guard_drain()` in `paste-guard.bash`][bash-drain] · [`__paste_guard_drain()` in `paste-guard.zsh`][zsh-drain]

A delayed part can arrive after the drain returns. An ordinary exit such as `head -n1` can leave unread input for the next reader, and a command that catches the signal and keeps reading still owns the terminal. [Default guard limits][defaults] · [Ordinary exits and signal handling][configs] · [Sender framing at handoff][framing]

[posix]: https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html
[linux-flush]: https://github.com/torvalds/linux/blob/7d0a66e4bb9081d75c82ec4957c50034cb0ea449/drivers/tty/n_tty.c#L1051-L1107
[rl-paste]: https://github.com/gnu-mirror-unofficial/readline/blob/5263c0d88064fda96292335d12eec1733f91cdc9/doc/rluser.texi#L543-L550
[zle-paste]: https://github.com/zsh-users/zsh/blob/232f9e5ff52b0fc175325b45876c1272c4cb53a9/Doc/Zsh/zle.yo#L2225-L2236
[rl-tty]: https://github.com/gnu-mirror-unofficial/readline/blob/5263c0d88064fda96292335d12eec1733f91cdc9/rltty.c#L503-L579
[zle-tty]: https://github.com/zsh-users/zsh/blob/232f9e5ff52b0fc175325b45876c1272c4cb53a9/Src/Zle/zle_main.c#L235-L296
[races-prompt]: ../evidence/2026-12-10-races.md#a-paste-in-two-parts-at-the-prompt
[rl-signals]: https://github.com/gnu-mirror-unofficial/readline/blob/5263c0d88064fda96292335d12eec1733f91cdc9/doc/rltech.texi#L1622-L1635
[zle-collector]: https://github.com/zsh-users/zsh/blob/232f9e5ff52b0fc175325b45876c1272c4cb53a9/Src/Zle/zle_misc.c#L798-L852
[bash-drain]: ../mitigations/bash/paste-guard.bash
[zsh-drain]: ../mitigations/zsh/paste-guard.zsh
[framing]: ../evidence/2026-12-10-filtering-sender.md#framing-at-job-handoff
[defaults]: ../evidence/2026-12-10-default-guard.md
[typeahead]: ../evidence/2026-12-10-default-guard.md#typeahead
[configs]: ../evidence/2026-12-10-guard-configurations.md
[guard-record]: ../evidence/2026-12-10-guards.md#baseline-prompt-guard-and-one-shot-flush
[readline-noflsh]: ../evidence/2026-12-22-readline-noflsh.md
[bash-guard]: ../mitigations/bash/README.md
[zsh-guard]: ../mitigations/zsh/README.md
