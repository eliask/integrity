# Alacritty: filter quit and suspend in bracketed paste

Add the usual quit and suspend characters, `^\` (U+001C) and `^Z` (U+001A), to the bracketed-paste filter in `alacritty/src/event.rs`. That branch already strips ESC and the interrupt character `^C` (U+0003). The kernel terminal device can act on a signal character before the receiving program reads the opening paste marker. [#9131][alacritty-9131] · [Paste handler][alacritty] · [Paste interface model][model]

PR #6729 added the interrupt filter. In #7328, a maintainer argued for leaving ordinary pastes unfiltered. [#6729][alacritty-6729] · [#7328][alacritty-7328]

Ghostty 1.3.0 provides a precedent for filtering quit and suspend along with interrupt. [Paste safety history](../docs/prior-art.md#timeline)

[alacritty-9131]: https://github.com/alacritty/alacritty/issues/9131
[alacritty]: https://github.com/alacritty/alacritty/blob/966f93a352aefc06ab26de9f34a5e85ab0e77a8a/alacritty/src/event.rs#L1377-L1419
[alacritty-6729]: https://github.com/alacritty/alacritty/pull/6729
[alacritty-7328]: https://github.com/alacritty/alacritty/issues/7328#issuecomment-1784637447
[model]: ../docs/model.md
