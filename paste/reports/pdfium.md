# PDFium: replace unresolved control codes in page text

Write U+FFFD (the replacement character) when an unresolved raw font code would appear in page text as a C0 control (U+0000 to U+001F). In `bug_1388_2.pdf`, `FPDFText_GetText()` should return `X � X` in place of `X \x1f X`. At character index 2, `FPDFText_GetUnicode()` should still return 31 and `FPDFText_HasUnicodeMapError()` should still return 1. [Chromium issue 594838299][pdfium] · [Fixture][fixture] · [PDFium text API][pdfium-api]

## Substitute when adding page text

In `core/fpdftext/cpdf_textpage.cpp`, `CPDF_TextPage::ProcessTextObjectItems()` records a nonzero unresolved code as `CharType::kNotUnicode`. Substitute the character in the page-text buffer when `AddCharInfo()` inserts such a control, and keep the character-to-text indices aligned with the resulting string. Preserve the deliberate hyphen marker, which is U+0002 in the per-character API and U+FFFE in page text. Add the full page-text assertion to `IsInvalidUnicode` alongside its existing per-character assertions. [Raw-code fallback][pdfium-fallback] · [Page-text insertion][pdfium-insert] · [Hyphen marker][hyphen]

A caller can check `FPDFText_HasUnicodeMapError()` for each character and replace flagged controls before use. Unresolved code zero leaves the flag clear. In `cm.pdf`, PDFium 159.0.8149.0 reports all ten unresolved delimiter codes through the per-character API, but page text includes only seven of them (U+0001 and U+0010–U+0015). [Partial-map cm.pdf][cm-partial] · [Text extraction comparison][extraction]

The maintainer treats 594838299 as a feature request and raised a possible API change. Earlier issue 42271103, for printable raw-code fallbacks, closed as working as intended. [Chromium issue 594838299][pdfium] · [Chromium issue 42271103][42271103]

[pdfium-api]: https://pdfium.googlesource.com/pdfium/+/7febbd6a81/public/fpdf_text.h#123
[pdfium-fallback]: https://pdfium.googlesource.com/pdfium/+/7febbd6a81/core/fpdftext/cpdf_textpage.cpp#1441
[pdfium-insert]: https://pdfium.googlesource.com/pdfium/+/7febbd6a81/core/fpdftext/cpdf_textpage.cpp#799
[fixture]: https://pdfium.googlesource.com/pdfium/+/7febbd6a81/testing/resources/bug_1388_2.pdf
[hyphen]: https://issues.chromium.org/issues/40643644
[pdfium]: https://issues.chromium.org/issues/594838299
[42271103]: https://issues.chromium.org/issues/42271103
[cm-partial]: https://github.com/user-attachments/files/36094290/cm.pdf
[extraction]: ../comparisons/text-extraction.md
