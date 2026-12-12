# tmux outer-terminal pastes

Review PR #6006, the open proposal to treat bracketed pastes from the terminal running tmux as text and keep each paste bound to its original target. [PR #6006][tmux-6006]

## Original signal failure

In issue #6003, a bracketed paste from the outer terminal sent `^C`, `^\` and `^Z` through to the pane unchanged. The pane’s terminal driver could act on them as interrupt, quit or suspend before Bash read the paste. With tmux 3.6 and Bash 5.3.9 in the pane, a later line ran in 5/5 pastes per signal character and in 0/5 pastes without one. [Issue #6003][tmux-6003] · [tmux trial results][tmux-evidence]

## What PR #6006 proposes

- Recognize paste markers before key handling and pass the body through as text. Pasted key sequences, mouse and focus events, and terminal replies would bypass their usual handlers.
- Choose the target when the paste starts and keep it for the whole paste. If the target closes, drop the remainder. Synchronized panes would still receive the paste, and panes behind a popup would be skipped.
- Escape controls in panes and popups as `paste-buffer` does, preserving split UTF-8. Send paste markers according to each recipient’s bracketed-paste mode while the same process is running. Text prompts would take valid text up to the first control without submitting it. Menus and single-key, numeric or vi-command prompts would receive nothing.
- End the paste after five seconds without input or if the client detaches, is locked or is suspended. A pane that received the opening marker would receive the closing marker.

The PR describes regression tests that check the exact bytes each pane receives. [PR #6006][tmux-6006]

[tmux-6003]: https://github.com/tmux/tmux/issues/6003
[tmux-6006]: https://github.com/tmux/tmux/pull/6006
[tmux-evidence]: ../evidence/2026-12-10-races.md#first-tmux-trials
