# Edition manifest 1

Use the edition manifest to check that a build's Unicode data is the data an edition ID names. A policy string pins its edition by ID, and each supported edition has one immutable manifest whose digest a build can recompute from the pinned upstream files. [Policy string 1](policy-string-1.md) · [Evaluation semantics](core-1.md)

## Members

Version 1 has exactly the members below.

| Member | Type and semantics |
| --- | --- |
| `manifest_schema` | Integer `1`. |
| `id` | Edition ID. |
| `unicode`, `emoji`, `cldr` | Version strings. Each must equal the corresponding component of `id`. |
| `algorithms` | Object with four keys `grapheme`, `normalization`, `script_extensions` and `emoji_sequences`. Each value has exactly `standard` (an `algorithm-standard` string), `revision` (positive integer) and `tailorings` (an array of distinct `tailoring-id` strings sorted in ASCII order). An empty tailoring set is an explicit `[]`. The edition fixes the standard, revision and tailorings for each key. |
| `files` | Object mapping each upstream snapshot's `input-file` filename to its lowercase `sha256-hex` content digest. Use pinned snapshot filenames, case preserved, without directory prefixes. Each name is unique. Canonical filename order follows JCS object key order. |

## Identifier grammars

The productions match the entire string. Literal letters are ASCII and case-sensitive. `ALPHA` and `DIGIT` are the ABNF core rules for ASCII letters and digits. Version components and revision numbers have no leading zero except the value `0`. [RFC 5234, Appendix B.1](https://www.rfc-editor.org/rfc/rfc5234.html#appendix-B.1) · [Case-sensitive ABNF strings](https://www.rfc-editor.org/rfc/rfc7405.html)

```abnf
lower              = %x61-7A
nonzero            = %x31-39
uint               = "0" / positive
positive           = nonzero *DIGIT
name               = lower *(lower / DIGIT) *("-" 1*(lower / DIGIT))
definition-id      = name "@" positive
unicode-version    = uint "." uint "." uint
emoji-version      = uint "." uint
cldr-version       = uint ["." uint ["." uint]]
edition-id         = %s"u" unicode-version %s"-e" emoji-version
                     %s"-cldr" cldr-version %s"-r" positive
hex-lower          = DIGIT / %x61-66
sha256-hex         = 64hex-lower
input-file         = 1*(ALPHA / DIGIT / "-" / "_") "." 1*(ALPHA / DIGIT)
algorithm-standard = name
tailoring-id       = definition-id
```

An edition revision is positive, starting at `r1`.

## Canonical form and digest

The canonical manifest is one UTF-8 JSON object written with the JSON Canonicalization Scheme (JCS). Every integer is a decimal `uint` from 0 through 9,007,199,254,740,991. Sort every object's property names lexicographically by their sequences of unsigned 16-bit UTF-16 values. Emit no insignificant whitespace, byte-order mark or terminal newline. Escape quotation mark and backslash, use `\b`, `\t`, `\n`, `\f` and `\r` for those controls and lowercase `\u00xx` for other C0 controls, and emit every other scalar directly in UTF-8. [RFC 8785, sections 3.1–3.2](https://www.rfc-editor.org/rfc/rfc8785.html#section-3)

Hash the manifest's canonical UTF-8 bytes after the ASCII domain `text-policy-edition-manifest-v1` and one NUL byte (`00`). The domain is outside the JSON. Encode the digest as 64 lowercase hex characters. A Unicode data, algorithm revision or tailoring change requires a new edition. Generated tables, representation details, budgets and policy catalogue entries are outside this manifest, so the catalogue's definitions carry their own permanence promise. [Permanence](policy-string-1.md#permanence)

## `u18.0.0-e18.0-cldr49-r1`

The manifest uses all 24 entries of the pinned `SHA256SUMS`, including the bundled upstream test corpora and Unicode notice. It uses each listed file's raw-byte hash. The whitespace, ordering and hash of the `SHA256SUMS` container are outside the digest preimage. [Pinned input list](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS)

| Algorithm key | Standard and revision | Profile of the standard and tailorings |
| --- | --- | --- |
| `grapheme` | `uax-29` revision 49 | Default extended grapheme boundaries, including Indic conjunct and emoji rules. No tailoring. [UAX #29](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries) |
| `normalization` | `uax-15` revision 58 | Canonical decomposition, ordering and composition, including Hangul. No tailoring. `non-nfc@1` separately defines its ledger segments. [UAX #15](https://www.unicode.org/reports/tr15/tr15-58.html) |
| `script_extensions` | `uax-24` revision 41 | Use the explicit `Script_Extensions` set where listed. Else use the singleton `Script` value, including the data's `Unknown` default. No tailoring. Script filtering by a rule or pack belongs to that definition. [UAX #24](https://www.unicode.org/reports/tr24/tr24-41.html) |
| `emoji_sequences` | `uts-51` revision 31 | Use Emoji 18.0 RGI membership, variation sequences and qualification data. Apply `cldr-annex-c@1` for valid flag tag sequence membership below. The `emoji@1` matcher decides which facts count as matches and how to bound them. [UTS #51](https://www.unicode.org/reports/tr51/tr51-31.html) |

`cldr-annex-c@1` selects CLDR `subdivision.xml` subdivision IDs and `region.xml` three-digit region IDs whose `idStatus` is `regular`, `deprecated` or `macroregion`. Expand compact XML range tokens by enumerating their inclusive final-character range with the preceding prefix fixed. Form each sequence from U+1F3F4, each ID ASCII character plus U+E0000, and U+E007F. These supplement the RGI data as a separate membership fact. [UTS #51 Annex C](https://www.unicode.org/reports/tr51/tr51-31.html#valid-emoji-tag-sequences) · [`annex_c` and `emoji_tables`](../../bounded-unicode/tools/generate_properties.py)

The edition digest is `6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded`. The complete manifest and its exact canonical string are in the edition vector, which the generator builds after verifying each pinned file hash. The installed-digest test recomputes the digest from the build's own manifest. [Independent vectors](vectors/vectors.json) · [Generator](vectors/make_vectors.py) · [Installed-digest test](../tests/edition_manifest.rs)
