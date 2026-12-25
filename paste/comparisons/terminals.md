# How terminals and multiplexers handle paste

Use a terminal paste gesture that filters Ctrl+C, Ctrl+backslash and Ctrl+Z with bracketed paste on or off. If the terminal prompts, choose the filtered paste. A multiplexer with its own paste command can handle text differently from paste through the host terminal.

## Terminals

Results at default settings cover the three usual Linux signal characters. **Visible symbols** means `␃`, `␜` and `␚`. **On** and **off** refer to bracketed paste, which adds start and end markers when enabled. **No text delivered** describes the recorded drop, including framing alone. [Linux defaults][linux-defaults] · [Terminal captures][gui-terminals] · [Filtering settings](../mitigations/terminals.md)

<!-- BEGIN TABLE: terminal-defaults -->

- **xterm 398-1**. Clipboard and middle-click: [Spaces][gui-terminals]. Text drop: [No text delivered][gui-terminals]. Filtering setting: [Yes, clipboard and middle-click](../mitigations/terminals.md#xterm).
- **GNOME Terminal 3.56.2-2**. Clipboard, middle-click and text drop: [Visible symbols][gui-terminals]. Filtering setting: [Built-in filter](../mitigations/terminals.md#built-in-filter-no-change-needed).
- **Xfce Terminal 1.1.4-1**. Clipboard and middle-click: [Visible symbols][gui-terminals]. Text drop: [Passed through][gui-terminals]. Filtering setting: [No setting for drops](../mitigations/terminals.md#xfce-terminal).
- **Konsole 4:25.04.2-1**. Clipboard, middle-click and text drop: [Prompt, default Cancel; removed or kept by choice][gui-terminals]. Filtering setting: [Yes, all three gestures](../mitigations/terminals.md#konsole).
- **Alacritty 0.15.1-3**. Clipboard and middle-click: [Off: passed through. On: Ctrl+C removed, Ctrl+backslash and Ctrl+Z passed through.][gui-terminals]. Text drop: [No text delivered][gui-terminals]. Filtering setting: [No setting](../mitigations/terminals.md#no-filtering-setting).
- **kitty 0.41.1-2+deb13u2**. Clipboard and middle-click: [Prompt, default visible symbols; **Paste anyway** keeps them][gui-terminals]. Text drop: [Passed through][gui-terminals]. Filtering setting: [Yes, clipboard and middle-click](../mitigations/terminals.md#kitty).
- **foot 1.21.0-2**. Clipboard, middle-click and text drop: [Removed][gui-terminals]. Filtering setting: [Built-in filter](../mitigations/terminals.md#built-in-filter-no-change-needed).
- **st 0.9.2-1**. Clipboard and middle-click: [Passed through][gui-terminals]. Text drop: [No text delivered][gui-terminals]. Filtering setting: [No setting](../mitigations/terminals.md#no-filtering-setting).
- **rxvt-unicode 9.31-3+b2**. Clipboard and middle-click: [Prompt, no default; `y` spaces, `p` kept][gui-terminals]. Text drop: [No text delivered][gui-terminals]. Filtering setting: [Choose `y`, clipboard and middle-click](../mitigations/terminals.md#rxvt-unicode).
- **Sakura 3.8.9-1**. Clipboard and middle-click: [Visible symbols][gui-terminals]. Text drop: [No text delivered][gui-terminals]. Filtering setting: [Built-in filter](../mitigations/terminals.md#built-in-filter-no-change-needed).
- **LXTerminal 0.4.1-1**. Clipboard and middle-click: [Visible symbols][gui-terminals]. Text drop: [No text delivered][gui-terminals]. Filtering setting: [Built-in filter](../mitigations/terminals.md#built-in-filter-no-change-needed).
- **WezTerm 20240203-110809-5046fc22**. Clipboard and middle-click: [Passed through][gui-terminals]. Text drop: [No text delivered][gui-terminals]. Filtering setting: [No setting](../mitigations/terminals.md#no-filtering-setting).
- **Ghostty 1.3.0 (advisory and source, unmeasured)**. Clipboard, middle-click and text drop: [Spaces][ghostty]. Filtering setting: [Built-in since 1.3.0][ghostty-advisory].

<!-- END TABLE: terminal-defaults -->

## Multiplexers

A multiplexer sits between the terminal and the shell, so it decides what a paste becomes in the pane. The December run measured tmux, Zellij, GNU Screen, dvtm, herdr and TUIOS against the conformance suite's cases. No multiplexer passed them all. [Results by route][conformance-routes] · [Zellij before and after #6155][conformance-zellij] · [tmux by stage][conformance-tmux]

## Terminal paste details

A prompt protects only through what it delivers after the answer. kitty’s default, **Sanitize and paste**, replaces the controls with visible symbols, and **Paste anyway** keeps them. Konsole’s default is **Cancel**; **Paste without control characters** removes them and **Paste everything** keeps them. rxvt-unicode’s prompt has no default: `y` replaces each run of controls with a space, `p` pastes them unchanged and `n` discards the paste. Xfce Terminal’s warning checks for line breaks, not control characters, and a paste it lets through has visible symbols. [Dialog choices in the captures][gui-terminals] · [kitty 0.41.1 prompt][kitty-prompt] · [Konsole 25.04.2 prompt][konsole-prompt] · [KDE default options][kde-dangerous] · [KDE default button][konsole-default] · [rxvt-unicode 9.31 prompt][rxvt-prompt] · [Xfce 1.1.4 warning check][xfce-warning]

Ghostty prompts for multiline pastes with bracketed paste off. The space replacements still apply to the delivered text. [Ghostty advisory][ghostty-advisory]

The kernel’s terminal device (tty) interprets enabled signal characters and can clear an unread bracketed-paste marker. xterm’s default `STTY` filter follows ASCII control assignments on the local tty, such as a local interrupt reassigned to Ctrl+G. A printable reassignment such as `%` falls outside the filter. A remote session or pane can have different assignments. [Bracketed paste][xterm-protocol] · [POSIX terminal interface](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html) · [xterm resource manual][xterm-manual] · [xterm filter][xterm-filter]

For these additional terminals, each result covers Ctrl+C, Ctrl+backslash and Ctrl+Z.

<!-- BEGIN TABLE: terminals -->

- **ghostty-web (`835eb274`)**
  - **Bracketed on.** Emits all three through browser paste and `Terminal.paste()`, with markers.
  - **Bracketed off.** Emits all three through both paths without markers.
  - **Sources.** [Browser paste][ghostty-web-browser] · [API paste][ghostty-web-api] · [Open PR #193][ghostty-web]
- **Windows Terminal (`5f3c142d`)**
  - **Bracketed on.** Removes all three.
  - **Bracketed off.** Same.
  - **Sources.** [Filter][windows-filter] · [Caller][windows-caller]
- **iTerm2 (`0827dc94`)**
  - **Bracketed on.** Removes all three.
  - **Bracketed off.** Same.
  - **Sources.** [Character set][iterm-set] · [Default flags][iterm-default] · [Encoding][iterm-encoding]
- **xterm.js 6.0.0 (`f447274f`)**
  - **Bracketed on.** Emits all three between paste markers.
  - **Bracketed off.** Emits all three.
  - **Sources.** [6.0.0 paste code][xtermjs-6]
- **xterm.js master (`196f7bca`)**
  - **Bracketed on.** Emits all three. Replaces Escape with `␛`.
  - **Bracketed off.** Emits all three.
  - **Sources.** [Master paste code][xtermjs-master]

<!-- END TABLE: terminals -->

For xterm.js and ghostty-web, the embedding application can filter paste output before forwarding it to the session. [xterm.js `onData`][xtermjs-6] · [ghostty-web report](../reports/ghostty-web.md)

## Paste markers in multiplexer panes

A multiplexer forwards terminal input into panes. Host terminal markers let it recognize an incoming paste, and the pane’s own setting determines whether the multiplexer forwards the text with markers. For the full conformance matrix across routes, see [conformance results][conformance-routes] and [Zellij before and after #6155][conformance-zellij]. [Pane framing at job handoff][sender-framing]

<!-- BEGIN TABLE: multiplexers -->

- **tmux 3.6 and 3.8a, host terminal paste**
  - **Pane bracketed on.** Forwards the body with all three controls and sends the markers.
  - **Pane bracketed off.** Forwards the body and drops the markers.
  - **Sources.** [3.6 forwarding][tmux-pane] · [3.8a forwarding][tmux-38a] · [tmux report](../reports/tmux.md)
- **tmux master (`b0b0698d`), host terminal paste**
  - **Pane bracketed on.** Escapes all three controls (as caret notation) and sends the markers. Remapped tty settings such as `stty intr %` or `stty istrip` still pass through.
  - **Pane bracketed off.** Escapes all three controls and drops the markers. Remapped tty settings still pass through.
  - **Sources.** [nicm’s change `44854257`][tmux-nicm] · [tmux report](../reports/tmux.md) · [Conformance by stage][conformance-tmux]
- **Zellij 0.45.1 and pre-#6155 upstream main (`34193e275`), recognized host paste**
  - **Pane bracketed on.** Forwards all three and sends the markers.
  - **Pane bracketed off.** Forwards all three and drops the markers.
  - **Sources.** [Interactive dispatch][zellij-input] · [Pane write][zellij-pane]
- **Zellij upstream main (`f5cd002b5`, after #6155), recognized host paste**
  - **Pane bracketed on.** Removes all three controls before framing and sends both markers. Remapped tty settings such as `stty intr %` or `stty istrip` still pass through.
  - **Pane bracketed off.** Removes all three controls and drops the markers. Remapped tty settings still pass through.
  - **Sources.** [#6155][zellij-6155] · [Pane write after #6155][zellij-adjust-paste] · [Zellij report](../reports/zellij.md) · [Before and after #6155][conformance-zellij]
- **Zellij (eliask/zellij `c4b878f1f`), recognized host paste**
  - **Pane bracketed on.** Removes all three and sends both markers. Refuses the paste on Linux and macOS when the pane’s current settings put an interrupt, quit or suspend key on a byte the paste can send, including the ESC in the markers, or strip input to seven bits.
  - **Pane bracketed off.** Same filter and refusal check. No markers are sent, so their ESC is not counted.
  - **Sources.** [Remapped signal check][zellij-fork] · [Marker check][zellij-marker] · [Seven-bit check][zellij-istrip] · [Earlier raw byte rows](../evidence/zellij/results/inventory.txt) · [Zellij report](../reports/zellij.md) · [Before and after #6155][conformance-zellij]

<!-- END TABLE: multiplexers -->

Zellij’s separate server paste action removes embedded paste markers. [Zellij server paste action][zellij-server] · [Interactive host paste dispatch][zellij-input]

## Other tests where a later line ran

The counts show pastes in which a later line ran without a separate press of Enter.

<!-- BEGIN TABLE: terminal-tests -->

- **xterm.js 6.0.0 npm package, bracketed browser paste into Bash 5.3.9**: A later line ran in 5/5 valid attempts with Ctrl+C and 0/5 without it. Each case had zero invalid attempts. [Browser-to-Bash results](../evidence/xtermjs-e2e/README.md#bash-behind-xtermjs)
- **Zellij pre-#6155 upstream main (`34193e275`) and eliask/zellij, pastes into unguarded `cat` in Bash and zsh**: With interrupt reassigned to `%`, a later line ran in 40/40 marked pastes on upstream main and 0/40 on eliask/zellij, which refused every paste in that case. A later line ran in 40/40 unmarked pastes carrying Ctrl+C on each build. Each total includes 20 pastes per shell. [Zellij results by case](../evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line)
- **tmux master (`b0b0698d`), host and native pastes in the December 2026 conformance run**: With the default `^C`, `^\` and `^Z`, a later line ran in 0/480 trials in Bash and zsh, host and native pastes alike. With the reader's tty set to `stty intr %` or `stty istrip`, a later line ran in 80/80 trials into `cat`. [tmux conformance by stage][conformance-tmux]
- **Zellij upstream main (`f5cd002b5`, after #6155), host and native pastes in the December 2026 conformance run**: With the default `^C`, `^\` and `^Z`, a later line ran in 0/480 trials in Bash and zsh, host and native pastes alike. With the reader's tty set to `stty intr %` or `stty istrip`, a later line ran in 80/80 trials into `cat`. [Zellij before and after #6155][conformance-zellij]

<!-- END TABLE: terminal-tests -->

[xterm-manual]: https://github.com/ThomasDickey/xterm-snapshots/blob/fe8ad111b0c8da7193a055341890a4703d49cd2f/xterm.man#L3442-L3474
[xterm-filter]: https://github.com/ThomasDickey/xterm-snapshots/blob/fe8ad111b0c8da7193a055341890a4703d49cd2f/button.c#L2582-L2692
[linux-defaults]: https://github.com/torvalds/linux/blob/07aa4b02beee4a457f4d96b3a26d1a51faa2538f/include/linux/termios_internal.h#L21-L35
[gui-terminals]: ../evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action
[ghostty]: https://github.com/ghostty-org/ghostty/commit/fe7427ed2a1a02aef85495b384cfb8f11ee5efc9
[ghostty-advisory]: https://github.com/ghostty-org/ghostty/security/advisories/GHSA-4jxv-xgrp-5m3r
[ghostty-web-browser]: https://github.com/coder/ghostty-web/blob/835eb2749f640a139693bb64fd67de3c1b50a598/lib/input-handler.ts#L909-L920
[ghostty-web-api]: https://github.com/coder/ghostty-web/blob/835eb2749f640a139693bb64fd67de3c1b50a598/lib/terminal.ts#L623-L644
[ghostty-web]: https://github.com/coder/ghostty-web/pull/193
[kitty-prompt]: https://github.com/kovidgoyal/kitty/blob/v0.41.1/kitty/window.py#L1795-L1853
[konsole-prompt]: https://github.com/KDE/konsole/blob/v25.04.2/src/terminalDisplay/TerminalDisplay.cpp#L2316-L2343
[konsole-default]: https://github.com/KDE/kwidgetsaddons/blob/v6.13.0/src/kmessagebox.cpp#L342-L351
[kde-dangerous]: https://github.com/KDE/kwidgetsaddons/blob/v6.13.0/src/kmessagebox.h#L438-L446
[rxvt-prompt]: https://sources.debian.org/src/rxvt-unicode/9.31-3/src/perl/confirm-paste
[xfce-warning]: https://sources.debian.org/src/xfce4-terminal/1.1.4-1/terminal/terminal-screen.c#L1822
[windows-filter]: https://github.com/microsoft/terminal/blob/5f3c142df103ee6b053012d56c3cc9dd4c0d30ba/src/types/utils.cpp#L632-L704
[windows-caller]: https://github.com/microsoft/terminal/blob/5f3c142df103ee6b053012d56c3cc9dd4c0d30ba/src/cascadia/TerminalControl/ControlCore.cpp#L1545-L1573
[iterm-set]: https://github.com/gnachman/iTerm2/blob/0827dc94f629b15fc1c23b2867ef8cf5c40204d7/sources/Pasting/iTermPasteHelper.m#L136-L142
[iterm-default]: https://github.com/gnachman/iTerm2/blob/0827dc94f629b15fc1c23b2867ef8cf5c40204d7/sources/Pasting/iTermPasteHelper.m#L431-L442
[iterm-encoding]: https://github.com/gnachman/iTerm2/blob/0827dc94f629b15fc1c23b2867ef8cf5c40204d7/sources/Pasting/iTermPasteHelper.m#L541-L558
[xtermjs-6]: https://github.com/xtermjs/xterm.js/blob/f447274f430fd22513f6adbf9862d19524471c04/src/browser/Clipboard.ts#L9-L55
[xtermjs-master]: https://github.com/xtermjs/xterm.js/blob/196f7bca6f8c60137c8ee7dbfdbb7859c5b2fe7b/src/browser/Clipboard.ts#L9-L58
[xterm-protocol]: https://github.com/ThomasDickey/xterm-snapshots/blob/fe8ad111b0c8da7193a055341890a4703d49cd2f/ctlseqs.ms#L3753-L3760
[sender-framing]: ../evidence/2026-12-10-filtering-sender.md#framing-at-job-handoff
[conformance-routes]: ../evidence/2026-12-14-conformance.md#routes
[conformance-zellij]: ../evidence/2026-12-14-conformance.md#zellij-before-and-after-6155
[conformance-tmux]: ../evidence/2026-12-14-conformance.md#tmux-stage-by-stage
[tmux-pane]: https://github.com/tmux/tmux/blob/0dac7fe434d029a4f0b819cba8eb7963df291990/window.c#L1215-L1232
[tmux-38a]: https://github.com/tmux/tmux/blob/f07aba2f99e150d262f28844c2ccd6a8a34fb809/window.c#L2052-L2069
[tmux-nicm]: https://github.com/tmux/tmux/commit/44854257
[zellij-input]: https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-client/src/input_handler.rs#L199-L224
[zellij-6155]: https://github.com/zellij-org/zellij/pull/6155
[zellij-adjust-paste]: https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-server/src/panes/terminal_pane.rs#L372-L391
[zellij-server]: https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-server/src/tab/mod.rs#L5531-L5555
[zellij-pane]: https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-server/src/panes/terminal_pane.rs#L372-L399
[zellij-fork]: https://github.com/eliask/zellij/commit/0c60b55fb604be858ddb32cda37b81dfa288546c
[zellij-marker]: https://github.com/eliask/zellij/commit/246592884876ecaa341ca5055c68ec2e67a328cd
[zellij-istrip]: https://github.com/eliask/zellij/commit/c4b878f1f91b7b71d58e7013abb7d948fa33c376
