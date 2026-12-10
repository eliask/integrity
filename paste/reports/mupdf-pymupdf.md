# PyMuPDF: return a replacement character for unmapped glyphs

PyMuPDF’s default `get_text()` returns raw font codes when it cannot map glyphs to Unicode, so a math delimiter can appear as a control character. Clear `TEXT_USE_CID_FOR_UNKNOWN_UNICODE` to get U+FFFD, the replacement character, for each unresolved glyph. [Text flag documentation][pymu-flag] · [PyMuPDF #5350][issue]

```python
page.get_text(flags=pymupdf.TEXTFLAGS_TEXT & ~pymupdf.TEXT_USE_CID_FOR_UNKNOWN_UNICODE)
```

In PyMuPDF 2.2, the ten delimiters missing from the Unicode map in `cm.pdf` give ten C0 controls (U+0000 to U+001F) with the default flags and ten replacement characters with the flag cleared. Clearing it also replaces unresolved codes that happen to match the intended character. PyMuPDF kept its default for compatibility and closed #5350. [Partial-map cm.pdf][cm-partial] · [PyMuPDF #5350][issue]

MuPDF’s `mutool convert -F text` already uses U+FFFD for unresolved glyphs. To recover the actual punctuation in both tools, add the TeX sized-delimiter names to MuPDF’s `scripts/texglyphlist.txt`. The symbolic Type 1 font loader uses the generated table to map names such as `parenleftbig`. [Raw-code substitution][mu-cid] · [Glyph list][mu-glyphs] · [Font loader][mu-font]

[pymu-flag]: https://github.com/pymupdf/PyMuPDF/blob/ac3ad01a923b647d7f963d288126259ca8a8fdbc/docs/vars.rst#L248-L250
[mu-cid]: https://github.com/ArtifexSoftware/mupdf/blob/f44eecc4/source/fitz/stext-device.c#L1217-L1229
[mu-font]: https://github.com/ArtifexSoftware/mupdf/blob/f44eecc4/source/pdf/pdf-font.c#L1013-L1052
[mu-glyphs]: https://github.com/ArtifexSoftware/mupdf/blob/f44eecc4/scripts/texglyphlist.txt
[cm-partial]: https://github.com/user-attachments/files/36094290/cm.pdf
[issue]: https://github.com/pymupdf/PyMuPDF/issues/5350
