# Ghostscript 10.08.1 `txtwrite` patch results

Patch 29251 recovered ten TeX delimiters that Ghostscript 10.08.1 wrote as control characters in `cm.pdf`. Patch 29250 fixed the encoding of all six occurrences of characters above U+FFFF in `cmex.pdf` in the affected formats. The three PDFs did not exercise U+FFFD replacement for unresolved control codes or isolated UTF-16 surrogates. [Rebuild and compare](#rebuilding-and-rerunning-the-test)

## Bug 710206 — TeX delimiters

The default text output from `cm.pdf` changed as follows, with runs of spaces collapsed.

```text
Release: b' \x00 \x01 \x10 \x11 \x12 \x13 \x02 \x03 \x14 \x15\r\n exp q,k x y z w\r\n 1\r\n'
Patched: b' ( ) ( ) ( ) [ ] [ ]\r\n exp q,k x y z w\r\n 1\r\n'
```

Counts are release → patched. C0 controls are U+0000–U+001F. The table excludes tab, line feed and carriage return. TextFormats 0 and 1 emit XML, so their control counts come from character references.

| PDF | TextFormat | C0 controls | Correct delimiters | Invalid C0 XML refs |
| --- | --- | ---: | ---: | ---: |
| `cm.pdf` | 0, 1 | 10 → 0 | 0/10 → 10/10 | 10 → 0 |
| `cm.pdf` | 2, 3 | 10 → 0 | 0/10 → 10/10 | — |
| `cmex.pdf` | 0–3 | 0 → 0 | 10/10 → 10/10 | 0 → 0 in 0, 1 |
| `arxiv.pdf` | 0 | 156 → 0 | 0/156 → 156/156 | 156 → 0 |
| `arxiv.pdf` | 1 | 218 → 0 | 0/218 → 218/218 | 218 → 0 |
| `arxiv.pdf` | 2, 3 | 156 → 0 | 0/156 → 156/156 | — |

The ten delimiters in `cmex.pdf` kept their punctuation and size variation selectors in both builds. Every format gained one correct pair of square brackets on page 37 of `arxiv.pdf`. Formats 2 and 3 still put the Computer Modern delimiters on a different line from their operands, and format 1 still repeats parts of the expression. [Per-format output and bounding boxes](checks.txt)

## Bug 710207 — Supplementary Unicode characters

A supplementary character has a code point above U+FFFF. For 𝑞 (U+1D45E) in `cmex.pdf`, format 3 changed `ed a0 b5 ed b1 9e` to the valid UTF-8 bytes `f0 9d 91 9e`. Formats 0 and 1 merged two XML character elements into one with a combined bounding box and the reference `&#x1d45e;`.

| PDF | TextFormat | Strict decode in native encoding | Invalid XML refs | Expat XML parse |
| --- | --- | --- | ---: | --- |
| `cm.pdf` | 0, 1 | UTF-8 pass → pass | 10 → 0 | Fail → pass |
| `cm.pdf` | 2 | UTF-16LE pass → pass | — | — |
| `cm.pdf` | 3 | UTF-8 pass → pass | — | — |
| `cmex.pdf` | 0, 1 | UTF-8 pass → pass | 12 → 0 | Fail → pass |
| `cmex.pdf` | 2 | UTF-16LE pass → pass | — | — |
| `cmex.pdf` | 3 | UTF-8 fail → pass | — | — |
| `arxiv.pdf` | 0 | UTF-8 pass → pass | 5,300 → 0 | Fail → pass |
| `arxiv.pdf` | 1 | UTF-8 pass → pass | 8,852 → 0 | Fail → pass |
| `arxiv.pdf` | 2 | UTF-16LE pass → pass | — | — |
| `arxiv.pdf` | 3 | UTF-8 fail → pass | — | — |

Invalid XML references include both controls and surrogate halves, the two UTF-16 code units representing a supplementary character. Expat parses the single `<page>` from `cm.pdf` or `cmex.pdf` directly. For the 37-page paper, the checker wraps the `<page>` elements in one `<pages>` root before parsing. Format 2 was byte-identical across builds for `cmex.pdf`. [`xml_status()` in `check_txtwrite.py`](check_txtwrite.py) · [Byte and parser diagnostics](checks.txt)

## Rebuilding and rerunning the test

Save the release tarball, both patches and the three PDFs in one directory under `target/`. Set `GS_INPUTS` to that directory's absolute path. [Release asset `ghostscript-10.08.1.tar.gz`][release] · [Delimiter patch `29251.patch`][patch206] · [Encoding patch `29250.patch`][patch207]

| File | Input |
| --- | --- |
| `cm.pdf` | [Attachment 29245][cm] |
| `cmex.pdf` | [Attachment 29246][cmex] |
| `arxiv.pdf` | [arXiv 2612.06276v1][paper] |

Run from the repository root in Bash on Linux with a C compiler, Make, `patch` and uv with a local Python interpreter. An empty diff means the diagnostics match for the three downloaded PDFs. The saved diagnostics begin with an earlier check that a local copy of `cm.pdf` matched attachment 29245 byte for byte. The recipe runs attachment 29245 once and compares from that attachment's first result onward. [Release checksums][release-checksums] · [`main()` in `check_txtwrite.py`](check_txtwrite.py) · [Saved diagnostics](checks.txt)

```bash
(
  set -e
  inputs=${GS_INPUTS:?Set GS_INPUTS to the directory of downloaded inputs}
  mkdir -p target
  work=$(mktemp -d "$PWD/target/gstest.XXXXXX")
  trap 'rm -r -- "$work"' EXIT
  (
    cd -- "$inputs"
    printf '%s  %s\n' \
      a5e504299d3a605b86d7306d73f8be37a4531a492de2bccc22f4c3ff3b1c6594 \
      ghostscript-10.08.1.tar.gz | sha256sum --strict -c -
  )
  sha256sum --strict -c paste/evidence/ghostscript/SHA256SUMS
  mkdir -p "$work/check/outputs" "$work/tmp"
  export TMPDIR="$work/tmp"
  for build in orig patched; do
    mkdir "$work/gs-$build"
    tar -xzf "$inputs/ghostscript-10.08.1.tar.gz" -C "$work/gs-$build" --strip-components=1
  done
  (cd "$work/gs-patched" && patch -p1 < "$inputs/29251.patch" && patch -p1 < "$inputs/29250.patch")
  for build in orig patched; do
    (cd "$work/gs-$build" &&
      ./configure --without-x --disable-cups --disable-gtk \
        --without-tesseract --without-libpaper --disable-dbus &&
      make -j "$(nproc)")
    gs="$work/gs-$build/bin/gs"
    "$gs" -dSAFER -dBATCH -dNOPAUSE -q --version
    for fixture in att-29245:cm att-29246:cmex arxiv:arxiv; do
      pdf="$inputs/${fixture#*:}.pdf"
      out="$work/check/outputs/$build-${fixture%%:*}"
      "$gs" -dSAFER -dBATCH -dNOPAUSE -q -sDEVICE=txtwrite -o "$out.default" "$pdf"
      for format in 0 1 2; do
        "$gs" -dSAFER -dBATCH -dNOPAUSE -q -sDEVICE=txtwrite -dTextFormat="$format" -o "$out.$format" "$pdf"
      done
      "$gs" -dSAFER -dBATCH -dNOPAUSE -q -sDEVICE=txtwrite -dTextFormat=3 -o - "$pdf" > "$out.3"
    done
  done
  UV_NO_CACHE=1 uv run --offline --no-project python -I \
    paste/evidence/ghostscript/check_txtwrite.py "$work/check/outputs" > "$work/check/checks.txt"
  sed -n '/^att-29245 format 0 /,$p' paste/evidence/ghostscript/checks.txt > "$work/check/expected.txt"
  diff -u "$work/check/expected.txt" "$work/check/checks.txt"
)
```

Omitting `-dTextFormat` gave the same bytes as format 3 for each PDF and build. Strict UTF-8 decoding of `cmex.pdf` format 3 failed at byte 93 in the release output and passed in the patched output. [Saved comparison](checks.txt)

[release]: https://github.com/ArtifexSoftware/ghostpdl-downloads/releases/download/gs10081/ghostscript-10.08.1.tar.gz
[release-checksums]: https://github.com/ArtifexSoftware/ghostpdl-downloads/releases/expanded_assets/gs10081
[patch206]: https://bugs.ghostscript.com/attachment.cgi?id=29251
[patch207]: https://bugs.ghostscript.com/attachment.cgi?id=29250
[cm]: https://bugs.ghostscript.com/attachment.cgi?id=29245
[cmex]: https://bugs.ghostscript.com/attachment.cgi?id=29246
[paper]: https://arxiv.org/pdf/2612.06276v1
