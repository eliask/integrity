# PDF text extraction when a glyph has no Unicode mapping

Give each PDF glyph a Unicode mapping when producing the document. When a map has gaps, recover the text from known glyph names and show U+FFFD (`�`) for unknown glyphs. A font code selects a drawing, so using it as a Unicode value can turn a printed bracket into a control character.

The printed `]` in equation (7) has glyph name `bracketrightbig` and font code 3. Depending on the extractor, it came out as `]`, U+0003, `�` or `(cid:3)`, a marker for an unresolved code. Some extractors omitted it. [Paper, page 5][paper] · [Cross-engine results][survey]

## Choose the fix

- **PDF producer.** With pdfLaTeX on TeX Live 2025, put `\input{glyphtounicode-cmex}` before `\documentclass` and rebuild with Unicode-map generation enabled (`\pdfgentounicode=1`). LaTeX 2026-06-01 supplies these standard math delimiter mappings for pdfLaTeX. NewTX-specific names still need package mappings. [NewTX and LaTeX report][producer] · [LaTeX release source][latex-load]
- **Extractor maintainer.** Keep explicit entries in `/ToUnicode`, the font’s map from glyph codes to characters. Fill missing entries from known glyph names. Use `�` for unresolved glyphs in ordinary text, and return raw codes only on request. [pdf.js lookup][js-new] · [Poppler mapping proposal][poppler] · [Ghostscript patch results][gs-test]
- **PyMuPDF caller.** Pass `flags=pymupdf.TEXTFLAGS_TEXT & ~pymupdf.TEXT_USE_CID_FOR_UNKNOWN_UNICODE` to `page.get_text()` for `�` in place of unresolved codes. [Flag documentation][pymu-doc] · [PyMuPDF #5350][pymu-issue]

## Extracted text

Both `cm.pdf` Computer Modern fixtures contain the same ten delimiters. One has no `/ToUnicode` map and one has a map that omits those codes. Control counts exclude tabs, line breaks and page separators used for layout. The † symbol marks a prediction from the linked code. A dash means no result. [No-map fixture][gs-cm] · [Partial-map fixture][cm-partial]

<details>
<summary>Font codes for the ten delimiters</summary>

NewTX’s `txexs` in the paper and Computer Modern’s `CMEX10` use the same glyph codes and names for these delimiters.

<!-- BEGIN TABLE: font-codes -->

| Decimal font codes | Glyph names, left and right | Intended text | Uses in the paper |
| --- | --- | --- | ---: |
| 0, 1 | `parenleftbig`, `parenrightbig` | `(` and `)` | 62 each |
| 2, 3 | `bracketleftbig`, `bracketrightbig` | `[` and `]` | 2 each |
| 16, 17 | `parenleftBig`, `parenrightBig` | `(` and `)` | 8 each |
| 18, 19 | `parenleftbigg`, `parenrightbigg` | `(` and `)` | 5 each |
| 20, 21 | `bracketleftbigg`, `bracketrightbigg` | `[` and `]` | 1 each |

[Font and code counts][survey]

<!-- END TABLE: font-codes -->

</details>

<!-- BEGIN TABLE: extraction-results -->

- **pdf.js pdfjs-dist 6.5.438 (`0a41533`), `getTextContent()`**
  - **Ten delimiters, `cm.pdf` with no map.** —
  - **Ten delimiters, `cm.pdf` with a partial map.** —
  - **arXiv 2612.06276v1.** 156 controls, including 62 NUL characters (U+0000). [Package extraction][js-issue] · [Release tag][js-release]
- **pdf.js development revision `c1e4e22a`, `getTextContent()`**
  - **Ten delimiters, `cm.pdf` with no map.** All ten delimiters via the built-in glyph names.† [Old lookup][js-old]
  - **Ten delimiters, `cm.pdf` with a partial map.** Ten raw font codes.† [Old lookup][js-old]
  - **arXiv 2612.06276v1.** —
- **pdf.js `6d3c154`, `getTextContent()`**
  - **Ten delimiters, `cm.pdf` with no map.** —
  - **Ten delimiters, `cm.pdf` with a partial map.** All ten delimiters.† [Lookup][js-new]
  - **arXiv 2612.06276v1.** All 156 delimiters, with explicit mappings preserved.† [Lookup][js-new]
- **Poppler 26.01.0 and 26.12.90 (`9b76a825`), `pdftotext`**
  - **Ten delimiters, `cm.pdf` with no map.** Both versions: nine controls. Code 0 is treated as an absent mapping, so the first parenthesis disappears. [Fallback][pop-src] · [Poppler #1892][poppler]
  - **Ten delimiters, `cm.pdf` with a partial map.** 26.01.0: nine controls. Code 0 is omitted. [Partial-map fixture][cm-partial] · [Poppler #1892][poppler]
  - **arXiv 2612.06276v1.** Both versions: 94 controls. All 62 code-0 parentheses disappear.
- **Ghostscript 10.08.1, `txtwrite`**
  - **Ten delimiters, `cm.pdf` with no map.** Ten raw codes, including NUL, in formats 2 and 3. Formats 0 and 1 contain ten invalid XML references instead. [Patch test][gs-test]
  - **Ten delimiters, `cm.pdf` with a partial map.** —
  - **arXiv 2612.06276v1.** 156 invalid control references in XML format 0 and 218 in format 1, which repeats part of the expression. Formats 2 and 3 contain 156 controls. Format 3 fails strict UTF-8 decoding. [Control counts][gs-test]
- **Ghostscript 10.08.1, `txtwrite` with patches 29251 and 29250**
  - **Ten delimiters, `cm.pdf` with no map.** All ten delimiters and zero controls across formats 0–3. [Patch test][gs-test]
  - **Ten delimiters, `cm.pdf` with a partial map.** —
  - **arXiv 2612.06276v1.** Zero controls and zero invalid XML references. Strict UTF-8 decoding passes for format 3, the default.
- **MuPDF 1.27.0, `mutool`**
  - **Ten delimiters, `cm.pdf` with no map.** `convert -F text` gives ten U+FFFD. With `-O use-cid-for-unknown-unicode`, it writes all ten font codes. Code 0 is written as `C0 80`, an invalid overlong UTF-8 encoding of U+0000. PyMuPDF returns U+0000 for code 0. [No-map output](#mupdf-and-pymupdf-output-for-the-no-map-fixture)
  - **Ten delimiters, `cm.pdf` with a partial map.** —
  - **arXiv 2612.06276v1.** `draw -F txt` gives zero glyph-derived controls and 1,018 U+FFFD, including both brackets in (7).
- **PyMuPDF 2.2 (MuPDF 1.28.6), `page.get_text()`**
  - **Ten delimiters, `cm.pdf` with no map.** Ten controls, including U+0000, by default. Ten U+FFFD with the raw-code flag cleared. [No-map output](#mupdf-and-pymupdf-output-for-the-no-map-fixture)
  - **Ten delimiters, `cm.pdf` with a partial map.** Ten controls by default and ten U+FFFD with the raw-code flag cleared. [PyMuPDF #5350][pymu-issue]
  - **arXiv 2612.06276v1.** 156 controls by default. Clearing the flag gives zero glyph-derived controls and 1,018 U+FFFD.
- **PDFium 159.0.8149.0, `FPDFText_GetText` via pypdfium2 5.15.2 `get_text_range()`**
  - **Ten delimiters, `cm.pdf` with no map.** —
  - **Ten delimiters, `cm.pdf` with a partial map.** Seven controls, U+0001 and U+0010–U+0015. Page text omits codes 0, 2 and 3. [PDFium report][pdfium-report]
  - **arXiv 2612.06276v1.** 90 controls. Both brackets in (7) disappear.
- **pypdf 7.3.0 and 7.3.1, `extract_text()`**
  - **Ten delimiters, `cm.pdf` with no map.** 7.3.1: three pairs of parentheses and two pairs of brackets.† [Glyph list][pypdf]
  - **Ten delimiters, `cm.pdf` with a partial map.** —
  - **arXiv 2612.06276v1.** 7.3.0: zero glyph-derived controls. Both brackets in (7) survive.
- **Apache PDFBox 1.8.16, `ExtractText`**
  - **Ten delimiters, `cm.pdf` with no map.** All ten delimiters. [Poppler #1892][poppler] · [Glyph list][pdfbox]
  - **Ten delimiters, `cm.pdf` with a partial map.** —
  - **arXiv 2612.06276v1.** Zero glyph-derived controls. Both brackets in (7) survive.
- **pdfminer.six 20260107, `extract_text()`**
  - **Ten delimiters, `cm.pdf` with no map.** An unresolved-code marker such as `(cid:0)` for the first parenthesis.† [Undefined-character handler][miner]
  - **Ten delimiters, `cm.pdf` with a partial map.** —
  - **arXiv 2612.06276v1.** Zero glyph-derived controls. Of 1,018 unresolved-code markers, 156 have delimiter codes, including `(cid:2)` and `(cid:3)` in equation (7).

[Comparison and versions][survey]

<!-- END TABLE: extraction-results -->

Firefox Developer Edition 162.0b5, with pdf.js 7.0.182, copied the 94 non-NUL controls from the paper. Firefox clipboard output with the merged lookup remains unverified. [Firefox report][js-issue] · [How to verify the merged lookup](../reports/pdfjs.md#verify-firefox-copy)

### MuPDF and PyMuPDF output for the no-map fixture

<details>
<summary>Raw output and SHA-256 for Ghostscript attachment 29245</summary>

In [Ghostscript attachment 29245][gs-cm], the CMEX10 font has no `/ToUnicode` map. The PDF’s SHA-256 is `3b96843ac66d3545aa54a37f3cd37a19c987384c216ddefe1300533688dcc7d3`.

MuPDF 1.27.0 uses `mutool`’s `convert` entry point with `-F text`. With the raw-code option, font code 0 is written as bytes `C0 80`.

```text
Default
'exp\n�\nq, k\n�\n�\nx\n�\n�\ny\n�\n�\nz\n�\n�\nw\n�\n\n1\n\n'

With use-cid-for-unknown-unicode
'exp\n\xc0\x80\nq, k\n\x01\n\x10\nx\n\x11\n\x12\ny\n\x13\n\x02\nz\n\x03\n\x14\nw\n\x15\n\n1\n\n'
```

The entry point in PyMuPDF 2.2 (MuPDF 1.28.6) is `page.get_text()`.

```text
Default
'exp\n\x00q, k\n\x01\n\x10\nx\n\x11\n\x12\ny\n\x13\n\x02\nz\n\x03\n\x14\nw\n\x15\n1\n'

With TEXT_USE_CID_FOR_UNKNOWN_UNICODE cleared
'exp\n�\nq, k\n�\n�\nx\n�\n�\ny\n�\n�\nz\n�\n�\nw\n�\n1\n'
```

</details>

[paper]: https://arxiv.org/pdf/2612.06276v1#page=5
[survey]: https://github.com/mozilla/pdf.js/issues/22718#issuecomment-7547780020
[producer]: ../reports/newtxmath-latex.md
[latex-load]: https://github.com/latex3/latex2e/blob/7c8574ae28a5b257f7b92cc1e5e317255644e40d/base/ltfinal.dtx#L715-L718
[js-new]: https://github.com/mozilla/pdf.js/blob/6d3c15448b36dfa6d3c3f412f4d731aba72ec068/src/core/fonts.js#L228-L251
[poppler]: https://gitlab.freedesktop.org/poppler/poppler/-/work_items/1892
[pymu-doc]: https://github.com/pymupdf/PyMuPDF/blob/ac3ad01a923b647d7f963d288126259ca8a8fdbc/docs/vars.rst#L248-L250
[pymu-issue]: https://github.com/pymupdf/PyMuPDF/issues/5350
[gs-cm]: https://bugs.ghostscript.com/attachment.cgi?id=29245
[cm-partial]: https://github.com/user-attachments/files/36094290/cm.pdf
[js-old]: https://github.com/mozilla/pdf.js/blob/c1e4e22a2c4e63c7215c2fab4ce43421f28179a4/src/core/fonts.js#L193-L221
[js-release]: https://github.com/mozilla/pdf.js/releases/tag/v6.5.438
[js-issue]: https://github.com/mozilla/pdf.js/issues/22718
[pop-src]: https://gitlab.freedesktop.org/poppler/poppler/-/blob/9b76a8252d1257e46af2133fbff03d280d948b4a/poppler/GfxFont.cc#L1277-1302
[gs-test]: ../evidence/ghostscript/2026-12-10-patch-test.md
[pdfium-report]: ../reports/pdfium.md
[pypdf]: https://github.com/py-pdf/pypdf/blob/bacdedfed0816feefba26955263afafe5dd94755/pypdf/_codecs/adobe_glyphs.py#L16925-L16981
[pdfbox]: https://github.com/apache/pdfbox/blob/3a7c86d4c6abfe10f62e38b175c70d8fd0809ce5/pdfbox/src/main/resources/org/apache/pdfbox/resources/additional_glyphlist.txt#L65-L118
[miner]: https://github.com/pdfminer/pdfminer.six/blob/9e1243c4ad000bf9bbe60e81fc8dde2fccc0ed3b/pdfminer/converter.py#L246-L268
