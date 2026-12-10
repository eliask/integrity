# WezTerm: replace tty signal characters in ordinary pastes

WezTerm forwards `^C` (U+0003), `^\` (U+001C) and `^Z` (U+001A) with bracketed paste on or off, leaving the kernel terminal device free to act on them as signals. Replace those characters with spaces in `TerminalState::send_paste` and keep `pane:send_text` and `--no-paste` for literal writes. [#8455][8455] · [Paste code][wezterm-src]

Clipboard paste and the multiplexer’s `SendPaste` request both reach `send_paste` for an ordinary local pane. The function already handles paste markers and line endings. [Paste code][wezterm-src]

Ghostty replaces a fixed list of control characters. xterm consults the assignments on its local kernel terminal device and follows eligible control values, such as an interrupt remapped to Ctrl+G. WezTerm tracks embedded paste markers separately in #7784. [Ghostty filter][ghostty] · [xterm filter][xterm] · [WezTerm #7784][7784]

VTE reported the foreground-command risk in 2015 and applied its filter with bracketed paste on or off. [Paste safety history](../docs/prior-art.md#timeline)

[wezterm-src]: https://github.com/wezterm/wezterm/blob/01821526971234923bc13a67bb3296556b56260f/term/src/terminalstate/mod.rs#L942-L970
[8455]: https://github.com/wezterm/wezterm/issues/8455
[7784]: https://github.com/wezterm/wezterm/issues/7784
[ghostty]: https://github.com/ghostty-org/ghostty/blob/83fb95624b0439ee660c2679b43b38c8b63769cd/src/input/paste.zig#L54-L77
[xterm]: https://github.com/ThomasDickey/xterm-snapshots/blob/fe8ad111b0c8da7193a055341890a4703d49cd2f/button.c#L2582-L2692
