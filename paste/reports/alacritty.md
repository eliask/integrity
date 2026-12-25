# Alacritty: filter quit and suspend in bracketed paste

Add the usual quit and suspend characters, `^\` (U+001C) and `^Z` (U+001A), to the bracketed-paste filter in `alacritty/src/event.rs`. That branch already strips ESC and the interrupt character `^C` (U+0003). The kernel terminal device can act on a signal character before the receiving program reads the opening paste marker. zsh's line editor turns quit and suspend off while editing, so these two show in Bash, not in zsh. [#9131][alacritty-9131] · [Reproduce on master][repro] · [Why the shell matters][reader-rules] · [Paste handler][alacritty] · [What terminal paste must guarantee][model]

The issue was closed on December 16 without a change, after the end-to-end reproduction on master was posted. PR #6729 added the interrupt filter. In #7328, a maintainer argued for leaving ordinary pastes unfiltered. [#6729][alacritty-6729] · [#7328][alacritty-7328]

Ghostty 1.3.0 provides a precedent for filtering quit and suspend along with interrupt. [Paste safety history](../docs/prior-art.md#timeline)

[alacritty-9131]: https://github.com/alacritty/alacritty/issues/9131
[alacritty]: https://github.com/alacritty/alacritty/blob/966f93a352aefc06ab26de9f34a5e85ab0e77a8a/alacritty/src/event.rs#L1377-L1419
[alacritty-6729]: https://github.com/alacritty/alacritty/pull/6729
[alacritty-7328]: https://github.com/alacritty/alacritty/issues/7328#issuecomment-1784637447
[model]: ../docs/model.md
[reader-rules]: ../docs/model.md#the-reader-sets-the-ttys-rules
[repro]: ../evidence/alacritty-9131/README.md
