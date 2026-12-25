# xterm.js: replace signal characters in paste output

xterm.js sends pasted `^C` (U+0003), `^\` (U+001C) and `^Z` (U+001A) through `onData` with bracketed paste on or off. An embedder can forward them to a terminal device that treats them as signals. In `paste()` in `src/browser/Clipboard.ts`, replace those three characters with visible symbols (`␃ ␜ ␚`), as #5716 did for ESC, or with spaces, before adding any paste markers or emitting the text. [Issue #6402][xtermjs-6402] · [6.0.0 paste code][xtermjs-6]

With xterm.js 6.0.0 relayed to Bash 5.3.9, a later line ran without Enter in 5/5 valid attempts with Ctrl+C and 0/5 without it. Each case had zero invalid attempts. The relay wrote the full paste, including both markers, to the pseudoterminal in each valid attempt. The terminal device can react to an interrupt before Bash reads the opening marker. [Browser-to-Bash results][e2e] · [What terminal paste must guarantee][model]

PR #5716 replaces ESC with U+241B `␛` in bracketed paste on master at `196f7bca`. The tested 6.0.0 release predates that change. Master at that revision still forwards all three signal characters. Embedders that need to send literal bytes can write them directly to the pseudoterminal. [Merged PR #5716][xtermjs-5716] · [Master paste code][xtermjs-master]

Ghostty 1.3.0 provides a precedent for replacing signal characters with spaces in both paste modes. [Paste safety history](../docs/prior-art.md#timeline)

[xtermjs-6402]: https://github.com/xtermjs/xterm.js/issues/6402
[xtermjs-6]: https://github.com/xtermjs/xterm.js/blob/f447274f430fd22513f6adbf9862d19524471c04/src/browser/Clipboard.ts#L9-L55
[xtermjs-master]: https://github.com/xtermjs/xterm.js/blob/196f7bca6f8c60137c8ee7dbfdbb7859c5b2fe7b/src/browser/Clipboard.ts#L9-L58
[xtermjs-5716]: https://github.com/xtermjs/xterm.js/pull/5716
[e2e]: ../evidence/xtermjs-e2e/README.md#bash-behind-xtermjs
[model]: ../docs/model.md
