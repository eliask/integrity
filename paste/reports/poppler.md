# Poppler: map sized TeX delimiters in pdftotext

Add the 16 TeX sized-delimiter names from #1892 to `poppler/NameToUnicodeTable.h`. Without them, the affected font path can send raw font codes to `pdftotext` in place of punctuation. The new entries recovered all ten delimiters in `cm.pdf` with Poppler 26.01.0 and 26.12.90. [Glyph-name table][pop-table] · [#1892][1892]

## Map the delimiters to base punctuation

Use the names `parenleft`, `parenright`, `bracketleft` and `bracketright`, each with the suffixes `big`, `Big`, `bigg` and `Bigg`. Map them to `(`, `)`, `[` and `]` respectively. LaTeX can append U+FE01, a size selector, while Poppler’s table holds one code point per name. [Mappings in #1892][1892]

When both the name lookup and `parseCharName()` fail in the affected `Gfx8BitFont` path, Poppler uses the raw code unless the PDF’s `/ToUnicode` map supplies an entry. In `cm.pdf`, code 0 means no mapping, so the first opening parenthesis disappears and nine delimiters become C0 controls (U+0000 to U+001F). [Glyph lookup][pop-src] · [Code-zero handling][pop-zero] · [Text extraction comparison][extraction]

Issue #191 covers the broader proposal to keep unresolved codes out of extracted text when they would appear as controls. [#191][191]

[pop-src]: https://gitlab.freedesktop.org/poppler/poppler/-/blob/9b76a8252d1257e46af2133fbff03d280d948b4a/poppler/GfxFont.cc#L1277-1302
[pop-table]: https://gitlab.freedesktop.org/poppler/poppler/-/blob/9b76a8252d1257e46af2133fbff03d280d948b4a/poppler/NameToUnicodeTable.h
[pop-zero]: https://gitlab.freedesktop.org/poppler/poppler/-/blob/9b76a8252d1257e46af2133fbff03d280d948b4a/poppler/CharCodeToUnicode.cc#L509-519
[extraction]: ../comparisons/text-extraction.md
[1892]: https://gitlab.freedesktop.org/poppler/poppler/-/work_items/1892
[191]: https://gitlab.freedesktop.org/poppler/poppler/-/work_items/191
