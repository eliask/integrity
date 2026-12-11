# How terminals and multiplexers handle paste

Use a terminal paste gesture that filters Ctrl+C, Ctrl+backslash and Ctrl+Z with bracketed paste on or off. If the terminal prompts, choose the filtered paste. A multiplexer with its own paste command can handle text differently from paste through the host terminal.

## Terminals

Results at default settings cover the three usual Linux signal characters. **Visible symbols** means `␃`, `␜` and `␚`. **On** and **off** refer to bracketed paste, which adds start and end markers when enabled. **No text delivered** describes the recorded drop, including framing alone. [Linux defaults][linux-defaults] · [Terminal captures][gui-terminals] · [Filtering settings](../mitigations/terminals.md)

<!-- BEGIN TABLE: terminal-defaults -->

| Terminal | Clipboard | Middle-click | Text drop | Filtering setting |
| --- | --- | --- | --- | --- |
| xterm 398-1 | [Spaces][gui-terminals] | [Spaces][gui-terminals] | [No text delivered][gui-terminals] | [Yes, clipboard and middle-click](../mitigations/terminals.md#xterm) |
| GNOME Terminal 3.56.2-2 | [Visible symbols][gui-terminals] | [Visible symbols][gui-terminals] | [Visible symbols][gui-terminals] | [Built-in filter](../mitigations/terminals.md#terminals-with-no-setting-available) |
| Xfce Terminal 1.1.4-1 | [Visible symbols][gui-terminals] | [Visible symbols][gui-terminals] | [Passed through][gui-terminals] | [No setting for drops](../mitigations/terminals.md#xfce-terminal) |
| Konsole 4:25.04.2-1 | [Prompt, default Cancel; removed or kept by choice][gui-terminals] | [Prompt, default Cancel; removed or kept by choice][gui-terminals] | [Prompt, default Cancel; removed or kept by choice][gui-terminals] | [Yes, all three gestures](../mitigations/terminals.md#konsole) |
| Alacritty 0.15.1-3 | [Off: passed through. On: Ctrl+C removed, Ctrl+backslash and Ctrl+Z passed through.][gui-terminals] | [Off: passed through. On: Ctrl+C removed, Ctrl+backslash and Ctrl+Z passed through.][gui-terminals] | [No text delivered][gui-terminals] | [No setting](../mitigations/terminals.md#terminals-with-no-setting-available) |
| kitty 0.41.1-2+deb13u2 | [Prompt, default visible symbols; **Paste anyway** keeps them][gui-terminals] | [Prompt, default visible symbols; **Paste anyway** keeps them][gui-terminals] | [Passed through][gui-terminals] | [Yes, clipboard and middle-click](../mitigations/terminals.md#kitty) |
| foot 1.21.0-2 | [Removed][gui-terminals] | [Removed][gui-terminals] | [Removed][gui-terminals] | [Built-in filter](../mitigations/terminals.md#terminals-with-no-setting-available) |
| st 0.9.2-1 | [Passed through][gui-terminals] | [Passed through][gui-terminals] | [No text delivered][gui-terminals] | [No setting](../mitigations/terminals.md#terminals-with-no-setting-available) |
| rxvt-unicode 9.31-3+b2 | [Prompt, no default; `y` spaces, `p` kept][gui-terminals] | [Prompt, no default; `y` spaces, `p` kept][gui-terminals] | [No text delivered][gui-terminals] | [Choose `y`, clipboard and middle-click](../mitigations/terminals.md#rxvt-unicode) |
| Sakura 3.8.9-1 | [Visible symbols][gui-terminals] | [Visible symbols][gui-terminals] | [No text delivered][gui-terminals] | [Built-in filter](../mitigations/terminals.md#terminals-with-no-setting-available) |
| LXTerminal 0.4.1-1 | [Visible symbols][gui-terminals] | [Visible symbols][gui-terminals] | [No text delivered][gui-terminals] | [Built-in filter](../mitigations/terminals.md#terminals-with-no-setting-available) |
| WezTerm 20240203-110809-5046fc22 | [Passed through][gui-terminals] | [Passed through][gui-terminals] | [No text delivered][gui-terminals] | [No setting](../mitigations/terminals.md#terminals-with-no-setting-available) |
| Ghostty 1.3.0 (advisory and source, unmeasured) | [Spaces][ghostty] | [Spaces][ghostty] | [Spaces][ghostty] | [Built-in since 1.3.0][ghostty-advisory] |

<!-- END TABLE: terminal-defaults -->

## Multiplexers

**Pass** means all 40 attempts across Bash and zsh passed. **Fail** means at least one valid attempt failed. **Invalid** means a required condition was missing, and **—** means no result. Host framing sends a paste containing an embedded end marker through the host terminal’s markers. Native framing uses the multiplexer’s own paste command. Zellij’s later-line counts cover marked pastes with controls the fork filters. [Fault classes and full results][conformance-checks] · [Zellij trials][zellij-trials]

<!-- BEGIN TABLE: multiplexer-faults -->

| Multiplexer | Canonical editing | Flow control | Input mappings | Editor bindings | Host framing | Native framing | Queue | Output | Later line ran | Note |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Zellij upstream main | [Fail][conformance] | [Fail][conformance] | [Pass][conformance] | [Pass][conformance] | [Fail][conformance] | [Pass][conformance] | [Pass][conformance] | [Pass][conformance] | [54/160 prompt, 320/360 `cat`][zellij-trials] | [Host paste forwards the control bytes.][sender-bytes] |
| Zellij filtering fork | [Pass][conformance] | [Pass][conformance] | [Pass][conformance] | [Pass][conformance] | [Fail][conformance] | [Pass][conformance] | [Pass][conformance] | [Pass][conformance] | [0/160 prompt, 0/360 `cat`][zellij-trials] | [The filter requires host paste markers.][sender-bytes] |
| tmux 3.6 | [Fail][conformance] | [Fail][conformance] | [Pass][conformance] | [Pass][conformance] | [Fail][conformance] | [Fail][conformance] | [Fail (39/40 pass)][conformance] | [Pass][conformance] | [5/5 per control, 0/5 plain](../evidence/2026-12-10-races.md#first-tmux-trials) at the Bash prompt. [2/10 Bash, 3/10 zsh](../evidence/2026-12-10-races.md#bash-and-zsh-in-the-pane) in guarded `cat` (16,000 B padding). | [One zsh queue trial delivered zero bytes to the ready reader.][conformance-checks] |
| herdr 0.9.5 | [Fail][conformance] | [Fail][conformance] | [Pass][conformance] | [Pass][conformance] | [Fail][conformance] | [—][conformance] | [Pass][conformance] | [Pass][conformance] | — | [The attached client was the paste entry point.][conformance-checks] |
| dvtm 0.15 | [Fail][conformance] | [Fail][conformance] | [Pass][conformance] | [Fail][conformance] | [Invalid][conformance] | [Invalid][conformance] | [Pass][conformance] | [Pass][conformance] | — | [The native paste delivered no frame.][conformance-checks] |
| GNU Screen 5.0.3 | [Fail][conformance] | [Fail][conformance] | [Pass][conformance] | [Pass][conformance] | [Fail][conformance] | [Invalid][conformance] | [Fail][conformance] | [Pass][conformance] | — | [Lost 1–11 bytes in 78/80 large reads.][conformance-checks] |
| TUIOS 0.13.3 | [Pass][conformance] | [Pass][conformance] | [Pass][conformance] | [Pass][conformance] | [Fail][conformance] | [Pass][conformance] | [Pass][conformance] | [Pass][conformance] | — | [Host paste removed the cursor-move sequence.][conformance-checks] |

<!-- END TABLE: multiplexer-faults -->

## Terminal paste details

A prompt protects only through what it delivers after the answer. kitty’s default, **Sanitize and paste**, replaces the controls with visible symbols, and **Paste anyway** keeps them. Konsole’s default is **Cancel**; **Paste without control characters** removes them and **Paste everything** keeps them. rxvt-unicode’s prompt has no default: `y` replaces each run of controls with a space, `p` pastes them unchanged and `n` discards the paste. Xfce Terminal’s warning checks for line breaks, not control characters, and a paste it lets through has visible symbols. [Dialog choices in the captures][gui-terminals] · [kitty 0.41.1 prompt][kitty-prompt] · [Konsole 25.04.2 prompt][konsole-prompt] · [KDE default options][kde-dangerous] · [KDE default button][konsole-default] · [rxvt-unicode 9.31 prompt][rxvt-prompt] · [Xfce 1.1.4 warning check][xfce-warning]

Ghostty prompts for multiline pastes with bracketed paste off. The space replacements still apply to the delivered text. [Ghostty advisory][ghostty-advisory]

The kernel’s terminal device (tty) interprets enabled signal characters and can clear an unread bracketed-paste marker. xterm’s default `STTY` filter follows ASCII control assignments on the local tty, such as a local interrupt reassigned to Ctrl+G. A printable reassignment such as `%` falls outside the filter. A remote session or pane can have different assignments. [Bracketed paste][xterm-protocol] · [POSIX terminal interface](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html) · [xterm resource manual][xterm-manual] · [xterm filter][xterm-filter]

For these additional terminals, each result covers Ctrl+C, Ctrl+backslash and Ctrl+Z.

<!-- BEGIN TABLE: terminals -->

| Terminal and revision | Bracketed on | Bracketed off | Sources |
| --- | --- | --- | --- |
| ghostty-web (`835eb274`) | Emits all three through browser paste and `Terminal.paste()`, with markers. | Emits all three through both paths without markers. | [Browser paste][ghostty-web-browser] · [API paste][ghostty-web-api] · [Open PR #193][ghostty-web] |
| Windows Terminal (`5f3c142d`) | Removes all three. | Same. | [Filter][windows-filter] · [Caller][windows-caller] |
| iTerm2 (`0827dc94`) | Removes all three. | Same. | [Character set][iterm-set] · [Default flags][iterm-default] · [Encoding][iterm-encoding] |
| xterm.js 6.0.0 (`f447274f`) | Emits all three between paste markers. | Emits all three. | [6.0.0 paste code][xtermjs-6] |
| xterm.js master (`196f7bca`) | Emits all three. Replaces Escape with `␛`. | Emits all three. | [Master paste code][xtermjs-master] |

<!-- END TABLE: terminals -->

For xterm.js and ghostty-web, the embedding application can filter paste output before forwarding it to the session. [xterm.js `onData`][xtermjs-6] · [ghostty-web report](../reports/ghostty-web.md)

## Paste markers in multiplexer panes

A multiplexer forwards terminal input into panes. Host terminal markers let it recognize an incoming paste. The pane’s own setting determines whether the multiplexer forwards the text with markers. [Pane framing at job handoff][sender-framing]

<!-- BEGIN TABLE: multiplexers -->

| Multiplexer and revision | Pane bracketed on | Pane bracketed off | Sources |
| --- | --- | --- | --- |
| tmux 3.6 and 3.8a, host terminal paste | Forwards the body with all three controls and sends the markers. | Forwards the body and drops the markers. | [3.6 forwarding][tmux-pane] · [3.8a forwarding][tmux-38a] · [tmux report](../reports/tmux.md) |
| Zellij upstream main (`34193e275`, reports 0.47.0), recognized host paste | Forwards all three and sends the markers. | Forwards all three and drops the markers. | [Interactive dispatch][zellij-input] · [Pane write][zellij-pane] |
| Zellij filtering fork (`c4b878f1f`), recognized host paste | Removes all three and sends both markers. Refuses the paste on Linux and macOS when the pane’s current settings put an interrupt, quit or suspend key on a byte the paste can send, including the ESC in the markers, or strip input to seven bits. | Same filter and refusal check. No markers are sent, so their ESC is not counted. | [Remapped signal check][zellij-fork] · [Marker check][zellij-marker] · [Seven-bit check][zellij-istrip] · [Earlier raw byte rows](../evidence/zellij/results/inventory.txt) |

<!-- END TABLE: multiplexers -->

Zellij’s separate server paste action removes embedded paste markers. [Zellij server paste action][zellij-server] · [Interactive host paste dispatch][zellij-input]

## Other tests where a later line ran

The counts show pastes in which a later line ran without a separate press of Enter.

<!-- BEGIN TABLE: terminal-tests -->

| Version and test method | Result |
| --- | --- |
| xterm.js 6.0.0 npm package, bracketed browser paste into Bash 5.3.9 | A later line ran in 5/5 valid attempts with Ctrl+C and 0/5 without it. Each case had zero invalid attempts. [Browser-to-Bash results](../evidence/xtermjs-e2e/README.md#bash-behind-xtermjs) |
| Zellij upstream main and filtering fork, pastes into unguarded `cat` in Bash and zsh | With interrupt reassigned to `%`, a later line ran in 40/40 marked pastes on upstream main and 0/40 on the fork, which refused every paste in that case. A later line ran in 40/40 unmarked pastes carrying Ctrl+C on each build. Each total includes 20 pastes per shell. [Zellij results by case](../evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line) |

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
[sender-bytes]: ../evidence/2026-12-10-filtering-sender.md#what-the-pane-receives
[zellij-trials]: ../evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line
[conformance]: ../evidence/2026-12-11-conformance.md#passes-by-route
[conformance-checks]: ../evidence/2026-12-11-conformance.md#what-each-pass-covers
[tmux-pane]: https://github.com/tmux/tmux/blob/0dac7fe434d029a4f0b819cba8eb7963df291990/window.c#L1215-L1232
[tmux-38a]: https://github.com/tmux/tmux/blob/f07aba2f99e150d262f28844c2ccd6a8a34fb809/window.c#L2052-L2069
[zellij-input]: https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-client/src/input_handler.rs#L199-L224
[zellij-server]: https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-server/src/tab/mod.rs#L5531-L5555
[zellij-pane]: https://github.com/zellij-org/zellij/blob/34193e2753feaa30971fa67b1953683d7bf83788/zellij-server/src/panes/terminal_pane.rs#L372-L399
[zellij-fork]: https://github.com/eliask/zellij/commit/0c60b55fb604be858ddb32cda37b81dfa288546c
[zellij-marker]: https://github.com/eliask/zellij/commit/246592884876ecaa341ca5055c68ec2e67a328cd
[zellij-istrip]: https://github.com/eliask/zellij/commit/c4b878f1f91b7b71d58e7013abb7d948fa33c376
