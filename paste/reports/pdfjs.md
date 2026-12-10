# pdf.js: recover glyphs omitted from partial Unicode maps

Merged PR #22721 uses glyph names to fill gaps in a simple Type 1 font’s `/ToUnicode` map, the PDF table that maps font codes to Unicode. It preserves explicit entries. Release 6.5.438 predates the fix, so verify clipboard output in a Firefox build that includes the merged lookup. [Merged lookup][js-new] · [Release 6.5.438][pdfjs-release]

## Verify Firefox copy

In a Firefox build whose bundled PDF viewer includes pdf.js commit `6d3c154`, open the partial-map `cm.pdf` in the built-in viewer. Copy the closing bracket after `z`. The clipboard should contain `]` (U+005D). The old Type 1 lookup skipped the built-in glyph names when the map had any entries and returned raw code 3 (U+0003) for that `bracketrightbig` glyph. [Partial-map cm.pdf][cm-partial] · [Merged PR #22721][pr] · [Old Type 1 lookup][js-old-lookup] · [Raw-code fallback][js-fallback]

## Filter explicitly mapped controls

The follow-up in #22718 proposes skipping glyph strings made solely of C0 controls (U+0000 to U+001F) or DEL (U+007F) while keeping their horizontal advance, the distance to the next glyph. It would also cover explicit mappings to those controls, with tab, line feed and carriage return kept in the output. [Follow-up in #22718][issue]

VTE reported in 2015 that pasted controls could end a foreground command and leave text for the shell. [Paste safety history](../docs/prior-art.md#timeline)

[js-old-lookup]: https://github.com/mozilla/pdf.js/blob/c1e4e22a2c4e63c7215c2fab4ce43421f28179a4/src/core/fonts.js#L193-L196
[js-fallback]: https://github.com/mozilla/pdf.js/blob/c1e4e22a2c4e63c7215c2fab4ce43421f28179a4/src/core/fonts.js#L3775-L3778
[js-new]: https://github.com/mozilla/pdf.js/blob/6d3c15448b36dfa6d3c3f412f4d731aba72ec068/src/core/fonts.js#L228-L251
[pdfjs-release]: https://github.com/mozilla/pdf.js/releases/tag/v6.5.438
[cm-partial]: https://github.com/user-attachments/files/36094290/cm.pdf
[issue]: https://github.com/mozilla/pdf.js/issues/22718
[pr]: https://github.com/mozilla/pdf.js/pull/22721
