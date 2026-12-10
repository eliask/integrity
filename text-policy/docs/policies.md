# Text profile rules and destination presets

Use a dated preset for a supported destination. For a field you control, build a profile from the checks, edits and length limits it needs. For example, `nfc@1` refuses `e\u{0301}`, and `to-nfc@1` produces `é`. [Rust API](design.md) · [Inspector commands](inspector.md#choose-an-operation)

## Destination presets

| Dated ID | Latest alias | Rule | Assurance |
| --- | --- | --- | --- |
| `x-post@2026-12` | `x` | NFC, 280 weighted characters and the standard post text checks | Pinned reference implementation |
| `bluesky-post@2026-12` | `bluesky` | 3,000 UTF-8 bytes and 300 grapheme clusters on the submitted text. Checks supplied facet ranges. | Published specification |

Assurance identifies the source of the rule. A published specification defines the field. A pinned reference implementation supplies behavior at a fixed version. An authoritative API directly answers a request, while empirical assurance describes behavior measured without such a contract. [X preset](consumers/x.md) · [Bluesky preset](consumers/bluesky.md) · [Verified upstream vectors](../tests/fixtures/presets/README.md)

## Custom checks and edits

A check carries no length limit. Set length independently with `limit(Unit, max)`. The builder rejects duplicate rules and limits, `lf@1` with `single-line@1`, and combinations where a check or edit is redundant. For example, `single-line@1` refuses the same breaks before and after `to-lf@1`. [`build` in profile.rs](../src/profile.rs)

CLDR is Unicode's Common Locale Data Repository. These checks use it for region and subdivision codes in tag sequences.

| Check | Refuses | Explicit edit | Data |
| --- | --- | --- | --- |
| `hidden-content@1` | Unexplained tag payloads | | Unicode 18.0.0, Emoji 18.0, CLDR 49 |
| `no-emoji@1` | Emoji spellings defined below | `remove-emoji@1` | Unicode 18.0.0, Emoji 18.0, CLDR 49 |
| `nfc@1` | Text that differs from its Unicode Normalization Form C (NFC) spelling | `to-nfc@1` | Unicode 18.0.0 |
| `lf@1` | Carriage return (CR), alone or followed by line feed (LF) | `to-lf@1` | Fixed scalar set |
| `single-line@1` | Hard line breaks | | Fixed scalar set |

Use the same ID to keep the same rule. A change to accepted spellings, finding boundaries or edit output requires a new ID. [Unicode input digests](../tools/ucd-18.0.0/SHA256SUMS)

## Hidden tag payloads

Unicode tag characters encode ASCII and usually stay invisible. A payload is a maximal run of U+E0020–U+E007E. `hidden-content@1` refuses the run at its original byte range except in two contexts.

- A black flag U+1F3F4 immediately followed by the payload and U+E007F CANCEL TAG. Subtract U+E0000 from each payload scalar to get ASCII. The result must be a lowercase subdivision ID such as `usca` or a three-digit region code with CLDR status `regular`, `deprecated` or `macroregion`. The sequence has at most 32 scalars including its base and terminator. [Emoji Annex C](https://www.unicode.org/reports/tr51/tr51-31.html#valid-emoji-tag-sequences)
- U+E0001 LANGUAGE TAG immediately before a payload whose entire ASCII spelling matches `[A-Za-z]{1,8}(-[A-Za-z0-9]{1,8})*`. For example, a legacy tag spelling `ja-JP` can precede Japanese text. [Unicode 18 §23.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

The language and cancellation markers themselves pass. So do controls that affect text direction or join letters, variation selectors that choose a glyph form, and other format characters such as zero-width break hints and byte-order marks. Use inspection when the supplied text is a fragment or deliberately quotes a bare payload. [Directional formatting](https://www.unicode.org/reports/tr9/tr9-52.html#Directional_Formatting_Characters) · [Special characters](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

## Emoji matching and removal

`no-emoji@1` matches the Unicode repertoire recommended for general interchange (RGI), valid flag tag sequences, registered emoji-presentation pairs, and multi-scalar minimally qualified or unqualified entries in the Emoji 18 test data. Both keycap spellings and standalone skin-tone or hair components from `Basic_Emoji` count. Plain digits, bare © and a lone regional indicator pass. [Emoji definitions](https://www.unicode.org/reports/tr51/tr51-31.html#Definitions) · [Emoji 18 spellings](../tools/ucd-18.0.0/emoji-test.txt)

Matching is bounded by the grapheme cluster, the group of characters Unicode treats as one text unit. A cluster of recognized elements separated by U+200D ZERO WIDTH JOINER can match in full. Otherwise, the check takes the longest match starting at each position and skips both scalars of every registered text-presentation pair ending in U+FE0E. [Presentation pairs](../tools/ucd-18.0.0/emoji-variation-sequences.txt) · [Grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)

`remove-emoji@1` deletes a cluster only if one match covers it in full. An attached combining mark can leave a partial match and cause a `SplitsGrapheme` conflict at the source cluster. A deletion can also create a match across the gap, as when removing 😀 from `🇫😀🇮`. The `CreatesEmoji` conflict gives the source ranges contributing to the new match. A successful edit keeps every other byte in order and passes `no-emoji@1`. [`matches` in emoji.rs](../src/emoji.rs) · [`apply` in rewrite.rs](../src/profile/rewrite.rs)

## Normalization and lines

NFC gives canonically equivalent spellings the same representation. An `nfc@1` finding covers the original segment whose NFC differs. Segments split before a scalar with combining class zero and `NFC_Quick_Check=Yes`. `to-nfc@1` performs canonical decomposition, ordering and composition, including Hangul. [Unicode normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

`lf@1` reports a CR followed by an LF (CRLF) or a lone CR as one span. `to-lf@1` replaces each with a single LF. `single-line@1` counts CRLF once and also refuses LF, vertical tab, form feed, CR, NEXT LINE (U+0085), line separator and paragraph separator. Decide how to join lines in the caller. [Unicode line-break data](../tools/ucd-18.0.0/LineBreak.txt)
