# How a bracket copied from a PDF interrupted `cat`

Firefox copied a printed `]` as U+0003, the usual Ctrl+C interrupt character. Pasted into `cat >> file`, that byte interrupted `cat`, and Bash ran the later lines of the paste as commands. Fix the missing Unicode mapping, and filter signal characters before sending ordinary paste. [Firefox report][firefox] · [Session report][session]

## Where to fix it

- **PDF producer.** Include Unicode mappings for the font’s glyphs. LaTeX 2026-06-01 supplies the standard CMEX names, from TeX’s math-extension font, for pdfLaTeX. NewTX-specific names still need package mappings. [LaTeX News 43, p. 5][latex] · [NewTX report](../reports/newtxmath-latex.md)
- **pdf.js.** Use the Type 1 font’s known glyph names for missing Unicode entries. PR #22721 merged that change as `6d3c154`. [Merged PR][pdfjs-pr] · [pdf.js report](../reports/pdfjs.md)
- **WezTerm.** Filter signal characters in ordinary paste before writing to the terminal device. [WezTerm report](../reports/wezterm.md)
- **Zellij.** Filter recognized ordinary paste before forwarding it into the pane, whether the pane requests paste markers or not. Upstream Zellij merged control filtering in [PR #6155](https://github.com/zellij-org/zellij/pull/6155). [Zellij report](../reports/zellij.md) · [eliask/zellij change][zellij-fork]

## From `]` on the page to U+0003 on the clipboard

In equation (7) of arXiv 2612.06276v1, the embedded NewTX font `txexs` draws `]` for font code 3, named `bracketrightbig`. The font’s `/ToUnicode` table, which tells an extractor what text each drawing represents, omits that code. [PDF, page 5][paper] · [Font encoding and Unicode map][font-evidence]

At pdf.js development revision `c1e4e22a`, the Type 1 lookup skipped built-in glyph names whenever the Unicode table had any entries. With no explicit `/Encoding` in the PDF, the missing entry fell back to the raw code. Firefox Developer Edition 162.0b5, with pdf.js 7.0.182, copied the bracket as U+0003. [Type 1 lookup][pdfjs-old] · [Raw-code fallback][pdfjs-fallback] · [Firefox report][firefox]

## From `cat` back to Bash

The reported Ctrl+Shift+V paste went from WezTerm `20240203-110809-5046fc22` on Windows 11 through ConPTY, Windows’ pseudoterminal, to a pane of Zellij 0.46.0, built from eliask/zellij at `78f82c29` before its paste filter. WezTerm at `b3ad8bfe` forwards U+0003, and that Zellij build removed only the paste markers before writing to the pane. [Session report][session] · [WezTerm paste][wezterm-paste] · [Zellij paste write][zellij-paste]

In the copied text, the first U+0003 sits at the end of equation (7), on line 369 of 2,355. Under default settings, the kernel’s terminal device (tty) treats that byte as Ctrl+C the moment it arrives while `cat` holds the foreground: it sends an interrupt to `cat` and discards the input `cat` has not yet read. Bash then reads the rest of the paste as typed input and runs its lines as commands. In 20/20 short, unmarked U+0003 pastes into `cat`, unguarded Bash 5.3.9 ran the next line. [POSIX terminal interface][posix] · [Foreground results][foreground]

[session]: https://github.com/wezterm/wezterm/issues/8455
[firefox]: https://github.com/mozilla/pdf.js/issues/22718
[latex]: https://www.latex-project.org/news/latex2e-news/ltnews43.pdf
[pdfjs-pr]: https://github.com/mozilla/pdf.js/pull/22721
[zellij-fork]: https://github.com/eliask/zellij/commit/8cd8e2622a648a3d09a68f662d6d1c61b7eab4e0
[paper]: https://arxiv.org/pdf/2612.06276v1#page=5
[pdfjs-old]: https://github.com/mozilla/pdf.js/blob/c1e4e22a2c4e63c7215c2fab4ce43421f28179a4/src/core/fonts.js#L193-L196
[pdfjs-fallback]: https://github.com/mozilla/pdf.js/blob/c1e4e22a2c4e63c7215c2fab4ce43421f28179a4/src/core/fonts.js#L3775-L3778
[wezterm-paste]: https://github.com/wezterm/wezterm/blob/b3ad8bfe8d733c12059e79cb1788d9debc0802ec/term/src/terminalstate/mod.rs#L942-L970
[zellij-paste]: https://github.com/eliask/zellij/blob/78f82c294d1eb3fd865ba84ed41015ca46d988ca/zellij-server/src/tab/mod.rs#L6151-L6172
[posix]: https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html
[foreground]: ../evidence/2026-12-10-guards.md#baseline-prompt-guard-and-one-shot-flush
[font-evidence]: https://github.com/mozilla/pdf.js/issues/22718#issuecomment-7547780020
