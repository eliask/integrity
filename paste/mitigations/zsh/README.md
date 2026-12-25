# zsh paste guard

Filter pasted controls in your terminal first ([terminal paste settings](../terminals.md)); add this guard to help zsh 5.9 keep pasted text in the editor and discard queued input after an interrupt. A later line can still run if the paste arrives as a command ends or if part of it arrives after the guard stops discarding. Wait for the prompt before typing again, since the guard can discard keystrokes as well. [Split-paste results](../../evidence/2026-12-10-default-guard.md#split-pastes) · [Keystroke results](../../evidence/2026-12-10-default-guard.md#typeahead)

## Install

In zsh, run this from the root of your checkout and add the printed line to the end of your `.zshrc` (`~/.zshrc` by default).

```zsh
printf 'source %q\n' "$PWD/paste/mitigations/zsh/paste-guard.zsh"
```

You need `stty`, the `zsh/system` module with `sysread`, and permission to change terminal settings. The guard refuses to install with `ttyctl -f`, which locks those settings. If you installed the earlier guard, remove its separate discard source line and any `stty noflsh` line you added for it.

Open a new interactive zsh session and verify that the output includes `__paste_guard_drain`.

```zsh
typeset -p precmd_functions
```

## Check that pasted lines stay in the editor

Paste both lines together at the zsh prompt.

```text
echo paste-check-one
echo paste-check-two
```

Both lines should stay editable. If either prints its message before you press Enter, the paste reached zsh as typing. Press Ctrl+C to clear the input.

## What the guard changes and its limits

At the prompt the guard sets `NOFLSH`, a terminal setting that keeps queued input when a signal is sent. That preserves an unread opening bracketed-paste marker (which tells the line editor to insert pasted text without running it) so zsh can recognize the paste. The guard restores your previous setting before commands and on normal shell exit. If `NOFLSH` is off during a command, a signal can clear that marker before the guard sets the flag again. [Command-end and handoff results](../../evidence/2026-12-10-default-guard.md#command-end)

On an interrupt at the prompt or a command status for interrupt, quit or suspend, the guard polls immediately for queued input using `sysread`. An empty queue returns silently. After receiving input, it reads until 100 ms of quiet or a 2-second limit. It prints a notice when it discards bytes or reaches the limit. An ordinary exit can still leave pasted lines for zsh. [Split pastes](../../evidence/2026-12-10-default-guard.md#split-pastes) · [Ordinary exits](../../evidence/2026-12-10-guard-configurations.md#when-the-program-ends-without-a-signal)
