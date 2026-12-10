# When pasted text becomes shell commands

A pasted Ctrl+C can interrupt the program reading the paste and leave later lines for the shell to run as commands. Have the terminal or multiplexer (the program that forwards input to a terminal pane) filter signal characters before the paste reaches the kernel’s terminal device. If the intended reader exits or stops, hold or discard the rest of that paste before another program can read it.

[Check whether a pasted Ctrl+C runs the next line](try/README.md) · [Compare terminal paste filters](comparisons/terminals.md)

## Why the shell runs a pasted line

Bracketed paste puts start and end markers around the text so the shell’s line editor can insert the lines for editing. With terminal signals enabled, the kernel handles the configured interrupt, quit and suspend characters (normally `^C`, `^\` and `^Z`) before a program can read them. A signal ordinarily clears queued input. [POSIX terminal interface](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html)

- **At the prompt**, a signal can clear an unread opening marker. A pasted end marker delivered unchanged to the editor can also end a paste early. If subsequent lines arrive as typing, a line break can submit a command. [Prompt timing](comparisons/shells.md#prompt-cancellation-and-reentry) · [Example of an embedded end marker](https://github.com/wezterm/wezterm/issues/7784)
- **During a command**, an interrupt can end the reader and leave the rest of the paste for the shell. Even a reader that exits normally after one line can leave unread input. [PDF-to-terminal case](cases/pdf-to-terminal.md) · [Ordinary exits](evidence/2026-12-10-guard-configurations.md#when-the-program-ends-without-a-signal)

## Filter before sending

The sender has to recognize ordinary paste and cover the configured signal characters, which can be reassigned. Filtering prevents those characters from sending signals. Keep the paste bound to its intended reader through handoff as well, so unread text stays with that reader or is discarded. [Filtering and handoff results](evidence/2026-12-10-filtering-sender.md) · [Paste interface contract](docs/model.md)

[Set up paste protection in your terminal](mitigations/terminals.md)

## What the shell guards cover

A local guard can preserve paste markers and discard queued input after a command reports an interrupt, quit or suspend status. Later input can still reach the next reader after the guard stops discarding. Choose the guide for your shell. [Bash paste guard](mitigations/bash/README.md) · [zsh paste guard](mitigations/zsh/README.md) · [Split-paste results](evidence/2026-12-10-default-guard.md#split-pastes)

## Find a component or run its checks

- [Find a component report](reports/README.md)
- [Compare PDF text extraction](comparisons/text-extraction.md)
- [Find dated precedents for paste fixes](docs/prior-art.md)
- [Run the shell guard checks](tests/README.md)
