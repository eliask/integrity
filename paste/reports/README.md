# Paste fixes and upstream reports

Check your component’s status and follow its next step to use a fix, review a patch or verify a merge.

<!-- BEGIN TABLE: report-index -->

| Component | Status | Next step |
| --- | --- | --- |
| [newtxmath and LaTeX](newtxmath-latex.md) | Standard math-extension mappings [shipped for pdfLaTeX][latex-pr] in LaTeX 2026-06-01. NewTX-specific mappings are pending. | [Review the missing NewTX mappings][newtx] |
| [pdf.js](pdfjs.md) | [PR #22721][pdfjs-pr] merged. Release 6.5.438 predates the fix. | [Verify Firefox clipboard output](pdfjs.md#verify-firefox-copy) |
| [Poppler](poppler.md) | [Poppler 26.12.90][extraction] still lacks the 16 sized-delimiter names. | [Review the mappings in #1892][poppler-1892] |
| [Ghostscript](ghostscript.md) | Two [tested patches for Ghostscript 10.08.1][gs-test] are attached to the `txtwrite` bug reports. | [Review the two patches](ghostscript.md#what-each-patch-corrects) |
| [MuPDF and PyMuPDF](mupdf-pymupdf.md) | PyMuPDF [kept its raw-code default][pymupdf]. Callers can request replacement characters. | [Clear the PyMuPDF raw-code flag][pymu-flag] |
| [PDFium](pdfium.md) | Replacing unresolved controls in page text is a feature request. | [Follow Chromium issue 594838299][pdfium] |
| [WezTerm](wezterm.md) | Signal-character substitution in ordinary pastes is pending. | [Follow WezTerm issue #8455][wezterm-8455] |
| [xterm.js](xtermjs.md) | [Merged PR #5716][xtermjs-pr] substitutes ESC in bracketed paste on [master at `196f7bca`][xtermjs-master]. The tested [6.0.0 release][xtermjs-results] predates the change. Both forward the usual interrupt, quit and suspend characters. | [Follow xterm.js issue #6402][xtermjs-6402] |
| [Alacritty](alacritty.md) | Bracketed paste strips ESC and interrupt. Quit and suspend still pass through; [#9131][alacritty-9131] was closed on December 16 without a change. | [Reproduce it on master](../evidence/alacritty-9131/README.md) |
| [kitty](kitty.md) | Sanitized paste displays DEL as `⑿`. | [Follow kitty issue #11116][kitty-11116] |
| [st](st.md) | Selection paste forwards ESC and the usual interrupt, quit and suspend characters. | [Filter in the selection handler][st-selection] |
| [ghostty-web](ghostty-web.md) | The change to replace controls with spaces in web pastes, with bracketed paste on or off, is open. | [Review PR #193][ghostty-web] |
| [Zellij](zellij.md) | [#6155][zellij-6155] filters pasted controls on main. Remapped tty settings, invalid UTF-8, the web client and paste exit codes [still fail][zellij-results]. | [Review what still fails](zellij.md#what-still-fails) |
| [tmux](tmux.md) | Master escapes controls in outer-terminal pastes. [PR #6029][tmux-6029] keeps pastes out of key handling and prompts; recipients and remapped signals [still fail][tmux-results]. | [Follow PR #6029][tmux-6029] |
| [Readline and Bash](readline-bash.md) | A [signal can clear queued input][prompt-results] while Readline is editing. | [Install the Bash guard](../mitigations/bash/README.md) |
| [zsh](zsh.md) | The local prompt guard has a [gap at command handoff][zsh-handoff]. | [Install the zsh guard](../mitigations/zsh/README.md) |
| [Linux man pages](linux-man-pages.md) | termios(3type) and TIOCPKT(2const) describe literal next, noncanonical input and packet-mode notifications differently from Linux. | [Compare the three passages with the kernel source](linux-man-pages.md) |

<!-- END TABLE: report-index -->

[latex-pr]: https://github.com/latex3/latex2e/pull/2010
[newtx]: https://github.com/LaTeX-Package-Repositories/msharpe/issues/7
[pdfjs-pr]: https://github.com/mozilla/pdf.js/pull/22721
[extraction]: ../comparisons/text-extraction.md#extracted-text
[poppler-1892]: https://gitlab.freedesktop.org/poppler/poppler/-/work_items/1892
[gs-test]: ../evidence/ghostscript/2026-12-10-patch-test.md
[pymupdf]: https://github.com/pymupdf/PyMuPDF/issues/5350
[pymu-flag]: https://github.com/pymupdf/PyMuPDF/blob/ac3ad01a923b647d7f963d288126259ca8a8fdbc/docs/vars.rst#L248-L250
[pdfium]: https://issues.chromium.org/issues/594838299
[wezterm-8455]: https://github.com/wezterm/wezterm/issues/8455
[xtermjs-master]: https://github.com/xtermjs/xterm.js/blob/196f7bca6f8c60137c8ee7dbfdbb7859c5b2fe7b/src/browser/Clipboard.ts#L9-L58
[xtermjs-results]: ../evidence/xtermjs-e2e/README.md
[xtermjs-pr]: https://github.com/xtermjs/xterm.js/pull/5716
[xtermjs-6402]: https://github.com/xtermjs/xterm.js/issues/6402
[alacritty-9131]: https://github.com/alacritty/alacritty/issues/9131
[kitty-11116]: https://github.com/kovidgoyal/kitty/issues/11116
[st-selection]: https://repo.or.cz/st.mirror.git/blob/fdaadd5b1e1bc900769b3c38031c0a658e5cd4da:/x.c
[ghostty-web]: https://github.com/coder/ghostty-web/pull/193
[zellij-6155]: https://github.com/zellij-org/zellij/pull/6155
[zellij-results]: ../evidence/2026-12-14-conformance.md#zellij-before-and-after-6155
[tmux-results]: ../evidence/2026-12-14-conformance.md#tmux-stage-by-stage
[tmux-6029]: https://github.com/tmux/tmux/pull/6029
[prompt-results]: ../evidence/2026-12-10-guards.md#which-control-characters-run-the-later-line
[zsh-handoff]: ../evidence/2026-12-10-default-guard.md#command-end
