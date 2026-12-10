# tmux: filter outer-terminal pastes before writing to the pane

Filter `^C`, `^\` and `^Z` in the outer-terminal paste branch of `server-client.c`, before `window_pane_paste()` sends the body to the pane. These characters reach the pane unchanged on that path. The escaping added in tmux 3.7 applies to stored buffers sent by `paste-buffer`, which uses a separate path. [Issue #6003][tmux-6003] · [Client dispatch][tmux-client] · [Pane write][tmux-pane] · [Stored-buffer change][tmux-buffer] · [tmux 3.7][tmux-37]

The client uses the outer terminal’s bracketed-paste markers to tell pasted text apart from keystrokes. The pane gets its own markers only if the application has enabled bracketed paste. The kernel terminal device in the pane can act on the interrupt, quit or suspend character before Bash reads the opening marker. [Pane write at `b2e969c`][tmux-later] · [Paste interface model][model]

VTE’s 2015 fix applied the same filter before forwarding clipboard text in either paste mode. [Paste safety history](../docs/prior-art.md#timeline)

With tmux 3.6 and Bash 5.3.9 in the pane, a later line ran in 5/5 bracketed pastes per signal character and in 0/5 bracketed pastes without a signal character. [tmux results][tmux-evidence]

[tmux-6003]: https://github.com/tmux/tmux/issues/6003
[tmux-buffer]: https://github.com/tmux/tmux/commit/5b3c642195a1fc5f555c490b6b78dae84697cc51
[tmux-client]: https://github.com/tmux/tmux/blob/0dac7fe434d029a4f0b819cba8eb7963df291990/server-client.c#L2398-L2417
[tmux-pane]: https://github.com/tmux/tmux/blob/0dac7fe434d029a4f0b819cba8eb7963df291990/window.c#L1215-L1232
[tmux-later]: https://github.com/tmux/tmux/blob/b2e969c4866688682bcf935524476e3e4c4d75a5/window.c#L2180-L2197
[tmux-37]: https://github.com/tmux/tmux/releases/tag/3.7
[tmux-evidence]: ../evidence/2026-12-10-races.md#first-tmux-trials
[model]: ../docs/model.md
