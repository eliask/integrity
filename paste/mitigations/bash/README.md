# Bash paste guard

Filter pasted controls in your terminal first ([terminal paste settings](../terminals.md)); add this guard to help Bash 5.3 on Linux keep pasted text in the editor and discard queued input after an interrupt. It was measured on Bash 5.3.9 only. Bash devel and Bash 5.3 on OpenBSD change how Readline handles signals and still run later pasted lines even with `NOFLSH` on ([Readline NOFLSH results](../../evidence/2026-12-22-readline-noflsh.md)). With the guard on, a later line ran in 6/20 trials when a 64 KiB paste containing Ctrl+C was sent in one chunk to `cat` through tmux. Wait for the prompt before typing again, since the guard can discard keystrokes. [64 KiB tmux results](../../evidence/2026-12-10-default-guard.md#large-pastes) · [Keystroke results](../../evidence/2026-12-10-default-guard.md#typeahead)

## Install

In Bash, run this from the root of your checkout and add the printed line to the end of `~/.bashrc`.

```bash
printf 'source %q\n' "$PWD/paste/mitigations/bash/paste-guard.bash"
```

If Bash starts as a login shell, make sure your login profile sources `~/.bashrc`. Bash uses the first readable file among `~/.bash_profile`, `~/.bash_login` and `~/.profile`, in that order. Add the following to that file if it does not already load `~/.bashrc`. If you have none of the three, create `~/.bash_profile`.

```bash
if [ -n "${BASH_VERSION:-}" ] && [ -r "$HOME/.bashrc" ]; then
    . "$HOME/.bashrc"
fi
```

You need Bash 5.1 or newer, `promptvars` on, and `stty` available. On macOS, use a newer Bash if `/bin/bash` is 3.2. If you installed the earlier guard, remove its separate discard source line and any `stty noflsh` line you added for it.

Open a new interactive Bash session and verify that the output includes `__paste_guard_drain`.

```bash
declare -p PROMPT_COMMAND
```

## Check that pasted lines stay in the editor

Paste both lines together at the Bash prompt.

```text
echo paste-check-one
echo paste-check-two
```

Both lines should stay editable. If either prints its message before you press Enter, the paste reached Bash as typing. Press Ctrl+C to clear the input.

## What the guard changes and its limits

The terminal can add start and end markers around a paste so Bash’s line editor knows to insert the text for editing. The guard keeps the terminal setting `NOFLSH` on for the session. With that setting, a terminal signal leaves input in the queue, including an unread opening paste marker. An `EXIT` trap restores the previous setting. Setting a new `EXIT` trap replaces it.

When a command reports an interrupt, quit or suspend status, the guard checks for queued input for up to 10 ms using Bash’s built-in `read`. An empty queue returns silently. After receiving input, it reads until 100 ms of quiet or a 2-second limit. It prints a notice when it discards bytes or reaches the limit. Parts of one paste can reach Bash separately and can arrive after the check ends. An ordinary exit can also leave pasted lines for Bash. [Split pastes](../../evidence/2026-12-10-default-guard.md#split-pastes) · [Ordinary exits](../../evidence/2026-12-10-guard-configurations.md#when-the-program-ends-without-a-signal)
