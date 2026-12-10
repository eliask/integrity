# Ghostscript txtwrite: patches for raw font codes and invalid Unicode

Merge both `txtwrite` patches for Ghostscript 10.08.1. Patch 29251 recovers delimiters that appeared as control codes in text and as invalid references in XML, and patch 29250 fixes invalid UTF-8 in TextFormat 3 and invalid XML references in formats 0 and 1 for characters above U+FFFF. Add tests for the two remaining fallback cases, an unmapped code that would become a control and an isolated UTF-16 surrogate (one half of a two-unit character). [Patch results][gs-test]

## What each patch corrects

- Bug 710206. Patch 29251 adds 16 TeX sized-delimiter names in the lookup used by `txt_get_unicode()`. In `cm.pdf`, all ten delimiters came back in each output format. Formats 0 and 1 previously had ten invalid XML references. Formats 2 and 3 had ten C0 controls (U+0000 to U+001F), including NUL. The patch also emits U+FFFD (the replacement character) if an unresolved raw code would be a C0 control. [Bug 710206][gs206] · [Patch 29251][patch206] · [cm.pdf][gs-cm] · [Lookup][gs-src]
- Bug 710207. Patch 29250 joins the UTF-16 halves before `write_simple_text()` emits UTF-8 or `escaped_Unicode()` emits XML, and substitutes U+FFFD for an isolated half. In `cmex.pdf`, format 3 changed 𝑞 (U+1D45E) from `ED A0 B5 ED B1 9E` to `F0 9D 91 9E`. Expat parsed the single `<page>` from each patched XML format (0 and 1). Format 2 encoded the character correctly in UTF-16LE in both builds. [Bug 710207][gs207] · [Patch 29250][patch207] · [Unicode results][gs-unicode]

[gs-src]: https://github.com/ArtifexSoftware/ghostpdl/blob/efca690e6c/devices/vector/doc_common.c#L421-L546
[gs206]: https://bugs.ghostscript.com/show_bug.cgi?id=710206
[gs207]: https://bugs.ghostscript.com/show_bug.cgi?id=710207
[gs-cm]: https://bugs.ghostscript.com/attachment.cgi?id=29245
[patch206]: https://bugs.ghostscript.com/attachment.cgi?id=29251
[patch207]: https://bugs.ghostscript.com/attachment.cgi?id=29250
[gs-test]: ../evidence/ghostscript/2026-12-10-patch-test.md
[gs-unicode]: ../evidence/ghostscript/2026-12-10-patch-test.md#bug-710207--supplementary-unicode-characters
