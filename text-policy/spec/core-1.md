# The `core@1` evaluation contract

`core@1` decides whether one field's text is admitted under a pinned `tp1:` policy: strict decoding, the policy's repair passes in a fixed order, a guard on the repaired candidate, NFC, and a check of the final output. A pass returns the accepted text with a complete repair ledger; a refusal returns every violation at the first stage that fails. To check an implementation, compare its decisions and ledgers with the semantic vectors; to check a ledger, replay each pass's records on that pass's input, which proves reconstruction, and evaluate the policy independently, which proves authorization. [Policy string 1](policy-string-1.md) · [Policy catalogue](../docs/policies.md) · [Semantic vectors](vectors/semantic-core-1.json)

Take the Unicode data and algorithms from the edition the policy names, and the matcher definitions, match boundaries and selector behaviour from the policy catalogue, whose Location entry gives each rule's match boundaries with an example. [Rule catalogue](../docs/policies.md#first-principles-rules)

## Evaluation stages

Let `x` be the strictly decoded original text, `c` the candidate after the preliminary repairs, and `y` the final output after NFC if the policy repairs `non-nfc`. Internal text is UTF-8. A pass requires every predicate and limit to hold, every change to have a ledger record, and the evaluation to complete within the operational caps.

| Stage | What applies | Effect of a match |
| --- | --- | --- |
| Input to an authorized repair pass | The one rule this pass repairs | Authorizes the rule's defined replacement at that match. The pass must satisfy its structural checks. |
| Candidate `c` | Every rejected rule and the selected repertoire | Refusal. NFC and the output checks do not run. |
| Output `y` | Every rejected rule and the selected repertoire | Refusal. |
| Output `y` | Every repaired rule, including NFC | Failed postcondition (`StillMatches`). |
| Output `y` | Every configured length limit | Refusal if a count falls outside its inclusive bounds. |

An unrestricted repertoire supplies a predicate that always succeeds. The source `x` has no rule guard. For example, label edge trimming removes a leading TAB before the candidate guards see it. With `repair(non-nfc)` alone, `"e\u{0301}"` reaches NFC and passes as `"\u{00E9}"`. With the Latin repertoire also selected, `"\u{212A}"` fails on the candidate even though its NFC is `"K"`. Candidate guards therefore constrain source spellings after authorized preliminary changes.

An implementation can reuse the candidate results for byte-identical output, so that an occurrence is never reported twice, but it still checks the repair postconditions. It can establish a postcondition by construction, as this implementation does for CR and NFC. These shortcuts must preserve the outcome, the violations and the ledger.

## Refusals

A refusal reports every violation at the first stage that fails, and nothing from a later stage. An evaluator never repairs or normalizes a refused value to look for more.

| Failing stage | Its violations |
| --- | --- |
| Strict ingress | The first malformed subsequence, with its range in the original input. |
| An authorized preliminary repair, in repair priority | Every structural conflict of that pass. No later pass runs. |
| Candidate `c` | Every match of every rejected rule and every repertoire failure. |
| Output `y` | Every match of every rejected rule, every repertoire failure, every failed repair postcondition and every violated length bound, including a maximum and a minimum violated at once. |

A violation is `(checkpoint, reason, location)`. The checkpoint is the failing stage, and for a preliminary repair also its rule.

| Reason | Content |
| --- | --- |
| `Rule` | The rejected rule and its match kind. |
| `OutsideRepertoire` | The match kind. The inspector displays the repertoire as `repertoire`, and machine-readable reports key it by `repertoire:outside_repertoire` (and its more specific `repertoire:*` siblings). |
| `RepairConflict` | The repaired rule and the cause: `ChangesGraphemeSegmentation` from a structural check, `StillMatches` from a postcondition. |
| `Limit` | The unit, the direction, the configured bound and the actual count of `y`. |
| `InvalidEncoding` | The encoding error, located in the input's own units. |

A location counts in the original input's units ([Coordinate units](#coordinate-units)). It is one exact range, two to 16 disjoint exact ranges, a conservative covering range, or the whole field for a limit. A location of more than 16 disjoint ranges is reported as its covering range. A violation whose correspondence cannot be established has a covering location over the whole input, `[0,len)`. This cap applies to violation locations only: a repair's `source` keeps every range.

Order the violations by the start of their location, then its end (for a disjoint location, the start of its first range and the end of its last), then catalogue order, then the order found. Catalogue order is `tag-payloads`, `emoji`, `direction-overrides`, `direction-marks`, `invisibles`, `controls`, `controls-except-tab-lf`, `controls-except-lf`, `styled-alphanumerics`, `width-forms`, `private-use`, `unassigned`, `object-replacements`, `non-nfc`, `cr`, `line-breaks`, `soft-hyphens`, `paste-debris`, `space-variants`, `hyphen-variants`, `nonstandard-separators`, `line-end-whitespace`, `outer-whitespace`, `repeated-spaces`, `detached-marks`, `excessive-marks`, `blank`, `blank-substitutes`, the repertoire, `mixed-script-words`, `latin-ligatures`, `word-joiners`, `source-controls`, `replacement-characters`, `apostrophe-variants`, `ideographic-space`, `direction-isolates`, then `direction-embeddings`. Whole-field limits follow the located violations, maxima before minima, each in unit order `bytes`, `scalars`, `utf16`, `graphemes`. Overlapping violations from different matchers are all kept.

A refusal carries the exact number of violations for each subject (each rule, the repertoire, each limit unit and direction, and the encoding) and the first 64 violations in this order, marked as truncated when there are more. Detail never turns a refusal into a capacity error. A copy of the refused value at the failing stage is optional diagnostic evidence, never accepted text. It is left out when it is longer than the output cap. A record written as JSON, with the diagnostic and every repair's text, is canonical JSON (RFC 8785) except that every character of the output-safety set that comes from the input is written as a lowercase `\uXXXX` escape (two for a character above U+FFFF), so a stored or printed record never carries a raw control, direction or invisible character. The set is every scalar with a class of the edition: controls, spaces other than U+0020, format characters, joiners, every variation selector, tags, private use, noncharacters and unassigned code points. A reader parses the same value either way, and the vectors hold values.

### Match kinds

A `Rule` violation, and an `OutsideRepertoire` violation, carries a match object that says what was found. Its members are `kind` and `name`, always, and `classes`, `scalar` and `tag` for some kinds. `kind` is one of the identifiers below, which an implementation spells exactly. The `scalar` member is the scalar's code point as a number, and is separate from kind `scalar`: twelve other kinds carry it too.

- **`scalar`**
  - **Members besides `kind` and `name`.** `classes`, `scalar`
  - **Produced by.** `direction-overrides`, `direction-isolates`, `direction-embeddings`, `direction-marks`, `invisibles`, `controls`, `controls-except-tab-lf`, `controls-except-lf`, `source-controls`, `width-forms`, `private-use`, `unassigned`, `object-replacements`, `replacement-characters`, `soft-hyphens`, `paste-debris`, `word-joiners`, `space-variants`, `hyphen-variants`, `latin-ligatures`, `apostrophe-variants`, `blank-substitutes`, and `nonstandard-separators` for U+2028, U+2029 and U+1680
  - **`name`, as this release writes it.** The scalar's Unicode name (a control's Unicode 1.0 name), or a label such as `PRIVATE USE` or `UNASSIGNED`, or `U+XXXX` where the build has no names.
- **`styled_compatibility`**
  - **Members besides `kind` and `name`.** `scalar`, `tag`
  - **Produced by.** `styled-alphanumerics`
  - **`name`, as this release writes it.** The scalar's name. `tag` is `<font>`, `<super>`, `<sub>`, `<circle>` or `<square>`, or `<compat>` for a Roman numeral (U+2160 to U+217F) or a parenthesized, bracketed or punctuated letter or digit (U+2474 to U+24B5, U+1F100 to U+1F10A and U+1F110 to U+1F12A).
- **`hard_break`**
  - **Members besides `kind` and `name`.** `scalar`
  - **Produced by.** `line-breaks`, for LF, VT, FF, U+0085, U+2028 and U+2029
  - **`name`, as this release writes it.** The scalar's name.
- **`cr`**
  - **Members besides `kind` and `name`.** `scalar`
  - **Produced by.** `cr`, `line-breaks`, for a CR not followed by LF
  - **`name`, as this release writes it.** The scalar's name.
- **`crlf`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `cr`, `line-breaks`, for a CR LF pair
  - **`name`, as this release writes it.** `CRLF`
- **`ideographic_space_context`**
  - **Members besides `kind` and `name`.** `scalar`
  - **Produced by.** `ideographic-space`
  - **`name`, as this release writes it.** The scalar's name.
- **`outside_repertoire`**
  - **Members besides `kind` and `name`.** `scalar`
  - **Produced by.** the repertoire, for a character outside every selected pack, located with the marks attached to it
  - **`name`, as this release writes it.** The scalar's name.
- **`unsupported_spelling`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** the repertoire, for a combining sequence whose base the packs admit but whose spelling no pack supports
  - **`name`, as this release writes it.** `spelling not supported by the selected packs`
- **`tag_payload`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `tag-payloads`
  - **`name`, as this release writes it.** `tag payload`
- **`emoji`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `emoji`
  - **`name`, as this release writes it.** `emoji`
- **`non_nfc`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `non-nfc`
  - **`name`, as this release writes it.** `non-NFC segment`
- **`line_end_whitespace`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `line-end-whitespace`
  - **`name`, as this release writes it.** `line-end whitespace`
- **`outer_whitespace`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `outer-whitespace`
  - **`name`, as this release writes it.** `outer whitespace`
- **`repeated_spaces`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `repeated-spaces`
  - **`name`, as this release writes it.** `repeated spaces`
- **`invalid_mark_sequence`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `detached-marks`; the repertoire, for a combining mark with no base
  - **`name`, as this release writes it.** `invalid combining mark sequence`
- **`excessive_marks`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `excessive-marks`
  - **`name`, as this release writes it.** `excessive combining marks`
- **`blank_field`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `blank`
  - **`name`, as this release writes it.** `blank field`
- **`mixed_script_word`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `mixed-script-words`
  - **`name`, as this release writes it.** `word with incompatible scripts`
- **`repeated_word_break`**
  - **Members besides `kind` and `name`.** `scalar`
  - **Produced by.** `invisibles`, for each U+200B after the first of a run at a Southeast Asian or Japanese word break, where one already marks the break
  - **`name`, as this release writes it.** The scalar's name.
- **`mark_after_joiner`**
  - **Members besides `kind` and `name`.** `scalar`
  - **Produced by.** `invisibles`, for a U+200C or U+200D directly before an Arabic-script combining mark after a joining Arabic letter: the mark belongs before the joiner
  - **`name`, as this release writes it.** The scalar's name.
- **`virama_joiner_pair`**
  - **Members besides `kind` and `name`.** none
  - **Produced by.** `invisibles`, for U+200D U+200C or U+200C U+200D directly after a virama, one match over both
  - **`name`, as this release writes it.** `joiner and non-joiner together after a virama`
- **`chillu_non_joiner`**
  - **Members besides `kind` and `name`.** `scalar`
  - **Produced by.** `invisibles`, for a U+200C whose nearest scalar before it other than U+200C is a Malayalam chillu
  - **`name`, as this release writes it.** The scalar's name.
- **`virama_zero_width_space`**
  - **Members besides `kind` and `name`.** `scalar`
  - **Produced by.** `invisibles`, for a U+200B whose run of U+200B and U+2060 stands between a virama and a letter of its script, outside a word break
  - **`name`, as this release writes it.** The scalar's name.
- **`ol_chiki_non_joiner`**
  - **Members besides `kind` and `name`.** `scalar`
  - **Produced by.** `invisibles`, for a U+200C whose nearest scalar before it other than U+200C is an Ol Chiki letter
  - **`name`, as this release writes it.** The scalar's name.
- **`sinhala_vowel_sign_non_joiner`**
  - **Members besides `kind` and `name`.** `scalar`
  - **Produced by.** `invisibles`, for a U+200C whose nearest scalar before it other than U+200C is a Sinhala dependent vowel sign (U+0DCF–U+0DD4, U+0DD6, U+0DD8–U+0DDF, U+0DF2 or U+0DF3) after a Sinhala letter
  - **`name`, as this release writes it.** The scalar's name.

A `RepairConflict` violation has no match object, only its rule and cause.

A repertoire violation's kind says which of three things is wrong: a character the packs do not cover (`outside_repertoire`), an admitted letter spelled with marks no pack supports (`unsupported_spelling`), or a mark with nothing to attach to (`invalid_mark_sequence`).

`classes` is always present for kind `scalar`, and is an empty array when the scalar has none of the classes, as for U+2010 under `hyphen-variants`. It lists the scalar's classes in this order: `Cc`, `Cf`, `White_Space`, `Bidi_Control`, `Join_Control`, `Variation_Selector`, `Default_Ignorable_Code_Point`, `Tag_Payload`, `Language_Tag`, `Cancel_Tag`, `Co`, `Noncharacter_Code_Point`, `Cn`. No other kind has `classes`.

The `name` strings are display text for people, not identifiers: decide on `kind`, `scalar`, `tag` and `classes`, never on `name`, which a later release may reword and which depends on the names a build carries. The vectors write this release's strings, and this release's runner compares them exactly; an evaluator that decides, locates and counts the same but words `name` differently still conforms.

### Active matchers

At the candidate, activate rejected rules, `controls-except-lf` where the policy repairs it, and the repertoire. At the output, also activate the postconditions of repaired rules. Each active matcher reports every complete occurrence with its own frozen match boundaries, which the catalogue's Location entry gives, and each occurrence is a violation.

For `ideographic-space`, contiguous runs of U+3000 adjacent to a CJK script letter (`Hani`, `Hira`, `Kana`, `Hang`, `Bopo`), listed CJK punctuation (U+3001, U+3002, U+300C, U+300D, U+300E, U+300F, U+3010, U+3011, U+30FB, U+301C, U+FF01, U+FF1F, U+FF08, U+FF09, U+FF0C, U+FF1A, U+FF1B), U+3007, or a fullwidth ASCII form (U+FF01..=U+FF5E) are admitted. `repertoire` delegates controls (`Cc`), `White_Space`, and format characters (`Cf`) other than `Prepended_Concatenation_Mark` to the dedicated rules only when the pinned policy contains an active rule (action other than `permit`) governing that class or subset, checked in precedence order `Cc`, then non-PCM `Cf`, then `White_Space`, so a pack never refuses a character that the policy's governing rule permits and never silently admits an ungoverned character: (1) `Cc` is delegated when any of `controls`, `controls-except-lf`, `controls-except-tab-lf` or `source-controls` is active; (2) non-PCM `Cf` is delegated as a whole when `invisibles` is active, and otherwise only for the exact non-PCM `Cf` subset governed by an active specific rule—`direction-overrides` (`Bidi_Control` other than U+200E, U+200F and U+061C), `direction-marks` (U+200E, U+200F and U+061C), `soft-hyphens` (U+00AD), `word-joiners` (U+2060), or `tag-payloads` (`Tag_Payload`, U+E0020..=U+E007E); (3) non-`Cc`, non-`Cf` `White_Space` is delegated as a whole when `nonstandard-separators` is active, and otherwise only for the exact subset governed by `space-variants` (U+00A0, U+2000..=U+200A, U+202F and U+205F), `ideographic-space` (U+3000) or `line-breaks` (U+2028 and U+2029). Otherwise the repertoire refuses unlisted scalars as outside the repertoire. Every pack shares the same non-ASCII symbol list, including U+2015, U+2264 and U+2265. A restricted repertoire may also carry up to 64 canonical sorted and coalesced explicit scalar spans (`uXXXX` or `uXXXX..uYYYY`, passing Gate 4 eligibility) alongside packs or on their own; explicit additions never override rules. `arabic-script` provides script membership only (155 `Allowed` Arabic `Lo` letters, 20 Arabic-Indic and Extended Arabic-Indic digits, seven TUS 18.0 section 9.2 punctuation marks, shared symbols, and the 12 basic combining marks U+064B..=U+0655 and U+0670 on admitted Arabic `Lo` bases). For `invisibles` and `detached-marks`, registered two-scalar non-emoji variation sequences from `StandardizedVariants.txt` and `IVD_Sequences.txt` are admitted alongside emoji sequences (while restricted packs still admit only pack-defined spellings).

`replacement-characters` matches U+FFFD REPLACEMENT CHARACTER as its own reject-only rule rather than widening `object-replacements` (U+FFFC). The two characters have different causes and remediations: U+FFFD signals that an earlier decoding step lost the original bytes (so the text must be recovered from its source encoding), whereas U+FFFC marks an embedded object dropped during copy-paste (which can be removed). Keeping them separate preserves `object-replacements`'s fixed-scalar contract, mirrors `review`'s distinction between `replacement-character` and `object-placeholder`, and lets encoding-test callers permit `replacement-characters` without permitting U+FFFC.

`prose` and `label` reject `replacement-characters`: across FLORES-200, U+FFFD appeared in 1 of 409,836 lines (mojibake from an earlier lossy decode), so in prose and labels it signals lost bytes. `source` omits `replacement-characters` and leaves U+FFFD to the review: across the repository corpus, U+FFFD appeared in 289 files and 2,936 places across 21 repositories, mostly deliberate uses in source code and tests (unicode-org unicodetools 92, PHP 28, Node 25, CLDR 16, TypeScript 15, and others) testing replacement behaviour and Unicode tooling. The rule remains available for any custom policy.

For `mixed-script-words` (and `review`'s word scan, which shares it), five transparent format characters do not end a word that has begun: U+00AD SOFT HYPHEN, U+2060 WORD JOINER, U+200E LEFT-TO-RIGHT MARK, U+200F RIGHT-TO-LEFT MARK and U+061C ARABIC LETTER MARK. These are the non-mark format characters governed by `soft-hyphens`, `word-joiners` and `direction-marks`, which `prose` permits. Combining marks (`Mn`, `Mc`, `Me`) already stay inside words; U+200B ZERO WIDTH SPACE continues to end words (for Southeast Asian and Japanese word breaks); U+200C and U+200D remain governed by `invisibles`; prepended concatenation marks are visible signs; and the remaining `Cf` and `Default_Ignorable_Code_Point` characters are unconditionally refused by `direction-overrides` or `invisibles`. Leading and trailing transparent characters do not widen a match span, and `review`'s odd-letter breakdown ignores them (including U+061C, whose `Script_Extensions` names `Arab Syrc Thaa`).

### Length limits

Final counts use the number of UTF-8 bytes, Unicode scalar values, 16-bit UTF-16 code units, or default extended grapheme clusters in `y`. Minima and maxima are independent across units.

With an unrestricted repertoire and no rules, `"a"` with minima of two scalars and two graphemes refuses with two violations: the scalar minimum, then the grapheme minimum, each with bound 2 and actual 1. The same input with a byte minimum of two and a grapheme maximum of zero refuses with the grapheme maximum (bound 0, actual 1), then the byte minimum (bound 2, actual 1).

Limits count the repaired output. With `repair(cr)` and maxima `scalars=2` and `utf16=0`, `"ab\r"` and `"ab\n"` both have `"ab\n"` as their output, and both refuse with the scalar maximum (bound 2, actual 3), then the UTF-16 maximum (bound 0, actual 3).

### Ingress and source coordinates

Decode strictly and report the first encoding error in source order. For UTF-8, report the first maximal subpart of an ill-formed sequence as `invalid_utf8`. For native UTF-16, report the first unpaired surrogate as `unpaired_high_surrogate` or `unpaired_low_surrogate` at `[i,i+1)` in code units. For raw UTF-16LE or UTF-16BE, read full two-byte units in the declared byte order after any consumed signature. An unpaired high or low surrogate starting at byte `i` has range `[i,i+2)`. If a high surrogate is followed by only one final byte, report `unpaired_high_surrogate` at the high surrogate's two-byte range. If every preceding unit decoded successfully, an odd trailing byte is `odd_utf16_byte_length` at `[len-1,len)`, where `len` is the supplied buffer length in bytes. [Unicode 18, encoding forms and maximal subparts](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-3/)

With `bom=strip`, an exact initial signature of raw UTF-8 (`EF BB BF`), UTF-16LE (`FF FE`) or UTF-16BE (`FE FF`) bytes is consumed and reported separately at its original range, `[0,3)` or `[0,2)`. At most one signature is consumed; a second U+FEFF is text. A signature directly before `#!` (the two scalars U+0023 U+0021, in the same encoding) is never consumed: the system runs a script with the interpreter it names only when its first bytes are `#!`, so the U+FEFF stays text, which `invisibles` refuses. Later offsets still count from byte zero of the supplied buffer. Already decoded text (a Rust `&str`, native UTF-16 units, a Python `str` or a JavaScript string) has no signature to strip: its leading U+FEFF is text. [`bom=strip`](policy-string-1.md#meaning)

With signature stripping enabled, the UTF-16LE bytes `FF FE 61 00 62` report the consumed signature at `[0,2)` and the encoding error at `[4,5)`. The UTF-16BE bytes `FE FF D8 00 DC` report the consumed signature at `[0,2)` and the unpaired high surrogate at `[2,4)`.

The ingress map projects decoded `x` back to the original input scalar by scalar. Raw UTF-8 shifts by the consumed signature's length. Raw UTF-16 maps each decoded scalar to two bytes, or four for a scalar above U+FFFF, after the signature; native UTF-16 maps it to one code unit, or two.

### Executed refusal examples

Each numbered case is what `text-inspect`, the inspector built from the source repository, reports with UTF-8 input, default caps and edition `u18`. `P` is `--policy prose --allow latin-text`. `L` is `--policy label --allow latin-text`. In the options, `-R` expands to `--reject`, `-E` to `--repair`, `-A` to `--allow` and `-M` to `--limit`. Input spells bytes using Bash `printf '%b'` escapes in a UTF-8 locale, with `\uXXXX` and `\UXXXXXXXX` for scalars. The violations give the original byte ranges, half-open.

The failing check is normative. Case 12 fails at the candidate check: `[0,3)` is the Kelvin sign in the original input, which NFC would turn into `K`. Case 17 fails at the output check, after NFC reorders the virama; case 18 at the candidate check, before NFC could put the virama last.

1. Input `\x03a\u202e`; options `-R controls -R direction-overrides`; fails at the Candidate check; violations in order, with original byte ranges: `controls` `[0,1)`; `direction-overrides` `[2,5)`
2. Input `\u202ea\U000e0061`; options `-R direction-overrides -R tag-payloads`; fails at the Candidate check; violations in order, with original byte ranges: `direction-overrides` `[0,3)`; `tag-payloads` `[4,8)`
3. Input `\u202ea\U0001f600`; options `-R direction-overrides -R emoji`; fails at the Candidate check; violations in order, with original byte ranges: `direction-overrides` `[0,3)`; `emoji` `[4,8)`
4. Input `x\u202e\u202d`; options `-R direction-overrides`; fails at the Candidate check; violations in order, with original byte ranges: `direction-overrides` `[1,4)`; `direction-overrides` `[4,7)`
5. Input `\u200ba\r`; options `-R paste-debris -R cr`; fails at the Candidate check; violations in order, with original byte ranges: `paste-debris` `[0,3)`; `cr` `[4,5)`
6. Input `\ta\r\n`; options `-R controls-except-tab-lf -R line-breaks`; fails at the Candidate check; violations in order, with original byte ranges: `line-breaks` `[2,4)`, CRLF
7. Input `\ue000a\U0001d400`; options `-R private-use -R styled-alphanumerics`; fails at the Candidate check; violations in order, with original byte ranges: `private-use` `[0,3)`; `styled-alphanumerics` `[4,8)`
8. Input `\ufdd0a\ue000`; options `-R private-use -R unassigned`; fails at the Candidate check; violations in order, with original byte ranges: `unassigned` `[0,3)`; `private-use` `[4,7)`
9. Input `p\u0430ypal`; options `P`; fails at the Candidate check; violations in order, with original byte ranges: `repertoire` `[1,3)`
10. Input `p\u0430ypal`; options `L -A cyrillic-text`; fails at the Candidate check; violations in order, with original byte ranges: `mixed-script-words` `[0,7)`
11. Input `\u0301a`; options `P`; fails at the Candidate check; violations in order, with original byte ranges: `detached-marks` `[0,2)`; `repertoire` `[0,2)`
12. Input `\u212a`; options `P`; fails at the Candidate check; violations in order, with original byte ranges: `repertoire` `[0,3)`
13. Input `a  b\nc`; options `L`; fails at the Candidate check; violations in order, with original byte ranges: `line-breaks` `[4,5)`
14. Input `a \u0301`; options `P`; fails at the Repair `line-end-whitespace` check; violations in order, with original byte ranges: `RepairConflict(ChangesGraphemeSegmentation)` of `line-end-whitespace` at `[0,1)` and `[2,4)`
15. Input `\u0600\u200c\x20`; options `-E paste-debris`; fails at the Repair `paste-debris` check; violations in order, with original byte ranges: `RepairConflict(ChangesGraphemeSegmentation)` of `paste-debris` at `[0,2)` and `[5,6)`
16. Input `\u202ea\u200b\u0301`; options `-R direction-overrides -E paste-debris`; fails at the Repair `paste-debris` check; violations in order, with original byte ranges: `RepairConflict(ChangesGraphemeSegmentation)` of `paste-debris` at `[3,4)` and `[7,9)`
17. Input `\u0915\u0301\u094d\u200d`; options `-R invisibles -E non-nfc`; fails at the Output check; violations in order, with original byte ranges: `invisibles` `[8,11)`
18. Input `\u0915\u094d\u0334\u200d`; options `-R invisibles -E non-nfc`; fails at the Candidate check; violations in order, with original byte ranges: `invisibles` `[8,11)`
19. Input `\x03\xff\xfe`; options `-R controls -M bytes=0`; fails at the Ingress check; violations in order, with original byte ranges: `InvalidEncoding` `[1,2)`
20. Input `a\xe2\x82`; options `-R controls`; fails at the Ingress check; violations in order, with original byte ranges: `InvalidEncoding` `[1,3)`
21. Input `a\u202e`; options `-R direction-overrides -M bytes=0`; fails at the Candidate check; violations in order, with original byte ranges: `direction-overrides` `[1,4)`
22. Input `\u00e9`; options `-M bytes=1`; fails at the Output check; violations in order, with original byte ranges: Byte maximum 1, actual 2, whole field
23. Input `\U0001f600`; options `-M utf16=1`; fails at the Output check; violations in order, with original byte ranges: UTF-16 maximum 1, actual 2, whole field
24. Input `e\u0301`; options `-M scalars=1`; fails at the Output check; violations in order, with original byte ranges: Scalar maximum 1, actual 2, whole field
25. Input `ab`; options `-M graphemes=1`; fails at the Output check; violations in order, with original byte ranges: Grapheme maximum 1, actual 2, whole field

Case 15 refuses because U+0600 is a prepended concatenation mark: deleting the non-joiner would join it to the following space. The release packages do not include `text-inspect`; build it in a checkout of the source repository and run a row from its root by substituting the row's input and expanded options. This runs row 1. In the JSON report, `refusal.at` is the failing check, `refusal.counts` the exact count per subject and `refusal.violations.items` the violations in order, each with its reason and location.

```sh
cargo build --locked --offline -p text-policy --bin text-inspect
printf '%b' '\x03a\u202e' |
  target/debug/text-inspect --format json --detail --reject controls --reject direction-overrides -
```

With `paste-debris` and `non-nfc` repaired, U+200B in `"a\u{0303}\u{200B}\u{0E01}"` survives the paste repair but matches it again after NFC, so the output check refuses with `StillMatches`. Repair postconditions run in the same output check as rejected rules.

## Coordinate units

Every range into text the caller holds counts in that text's native unit: input locations (a violation's location, a repair's `source`, a consumed signature and inspection locations) count in the input as the caller passed it, and a repair's `surviving` counts in the accepted value the caller receives. Only a repair's `before` always counts UTF-8 bytes, because it points into an intermediate pass input that the caller never holds and replay runs over. Every range is half-open.

- Rust `Input::str`, `Input::utf8_bytes`; C `tp_admit_bytes` with `TP_ENCODING_UTF8`
  - **Input locations count.** bytes of the input, a consumed signature included
  - **Accepted value.** UTF-8 (`&str`, C `tp_admission_accepted_utf8`)
  - **`surviving` counts.** UTF-8 bytes
- Rust `Input::utf16_le_bytes`, `Input::utf16_be_bytes`; C `tp_admit_bytes` with `TP_ENCODING_UTF16_LE` or `_BE`
  - **Input locations count.** bytes of the input
  - **Accepted value.** UTF-8
  - **`surviving` counts.** UTF-8 bytes
- Rust `Input::utf16_units`; C `tp_admit_utf16`
  - **Input locations count.** UTF-16 code units
  - **Accepted value.** UTF-8
  - **`surviving` counts.** UTF-8 bytes
- Python `str`
  - **Input locations count.** code points of the `str`; every surrogate code point in a `str` is unpaired, even a high one followed by a low one, and the first is refused at its code point
  - **Accepted value.** `str`
  - **`surviving` counts.** code points
- Python `bytes` as `utf-8`, `utf-16-le` or `utf-16-be`
  - **Input locations count.** bytes of the input
  - **Accepted value.** `str`
  - **`surviving` counts.** code points
- Python `bytes` as `utf-16-native`
  - **Input locations count.** UTF-16 code units
  - **Accepted value.** `str`
  - **`surviving` counts.** code points
- JavaScript string
  - **Input locations count.** UTF-16 code units
  - **Accepted value.** string
  - **`surviving` counts.** UTF-16 code units
- JavaScript `Uint8Array` as UTF-8, UTF-16LE or UTF-16BE
  - **Input locations count.** bytes of the input
  - **Accepted value.** string
  - **`surviving` counts.** UTF-16 code units
- JavaScript `Uint8Array` as native UTF-16
  - **Input locations count.** UTF-16 code units
  - **Accepted value.** string
  - **`surviving` counts.** UTF-16 code units

Compare results across bindings after converting ranges to one coordinate system: the same evaluation gives the same records up to units, so a Python and a Rust caller see different numbers for the same range. Every record names the input's form in `ingress`: its `encoding`, the `offset_unit` its original ranges count in, and the `consumed_signature`, so a stored pass or refusal reads alone. Every range is half-open, `[start,end)`, though JSON writes it as the array `[start,end]`.

## Coordinate ceiling

This implementation addresses text with 32-bit offsets, so its input and output caps are at most 4,294,967,295 bytes. A larger requested cap is clamped to that value, and the cap accessors (`Options::input_bytes`, `output_bytes`) report the clamped value. The storage cap is not clamped. [The caps and their defaults](../docs/guarantees.md#enforced-limits)

An input longer than the input cap is not decoded or evaluated, and an evaluation that needs more output or working storage than its cap stops. Either is an operation error (`OperationError::InputTooLarge` or `OperationError::Capacity`; in C `TP_STATUS_INPUT_TOO_LARGE`, `TP_STATUS_OUTPUT_CAPACITY` or `TP_STATUS_STORAGE_CAPACITY`): no decision, not a policy refusal, not malformed text and not an inspection of a prefix. Withhold the text.

The ceiling belongs to this implementation, not to `core`. A later implementation can evaluate longer texts without changing any policy's identity or the meaning of any range, and policy length bounds go up to 9,007,199,254,740,991 whatever the ceiling: a policy bound and an installation's ability to evaluate a particular text are different things.

## Repair records

Each record in an accepted text's ledger is one coalesced edit of one repair pass, with five fields.

| Field | Meaning |
| --- | --- |
| `rule` | The repairable rule whose pass made the edit. |
| `before` | The replaced range: half-open UTF-8 bytes of that pass's input. The first pass's input is the decoded text `x`; each later pass's input is the previous pass's output. Never empty. |
| `replacement` | The exact text that replaces `before` in the pass output; empty for a deletion. |
| `source` | Where `before` came from in the original input, in the input's units: `Exact(range)`, one range established exactly; `Disjoint(ranges)`, two or more exact ranges in ascending order with gaps between them, where an earlier deletion left holes; or `Covering(range)`, a conservative range covering everything that can have contributed. |
| `surviving` | Where the bytes of `replacement` that survive the later passes lie in the accepted text, when they form one nonempty contiguous range; otherwise absent. |

A replacement that survives only in part can still have a `surviving` range. A deletion never has one. An absent `surviving` does not by itself establish that nothing survived: the surviving bytes can be split.

The ledger lists the passes in repair priority and each pass's records in ascending `before` order. Two complete ledgers for the same evaluation agree on every record and every field: the ledger is a function of the policy, the edition and the original input with its encoding, never of the implementation. A record's rule gives its impact (`spelling`, `layout` or `discarded_whitespace`, in the [repair priority table](#repair-priority); `RuleId::repair_impact` in Rust); the record does not repeat it.

## Repair replay

Replay rebuilds the accepted text from the decoded input `x`, after strict decoding and any consumed signature, and the ledger, pass by pass. Apply each pass's records to that pass's input as one sweep: copy the bytes before the first record, its replacement, the bytes up to the next record, and so on, then the rest. Every `before` range of a pass counts in that pass's input as it was before the pass ran; never shift a range by earlier records of the same pass or of earlier passes. The sweep's result is the next pass's input, and the last result must equal the accepted text byte for byte.

A verifier rejects a ledger whose records

- name a rule that the policy does not repair, or a rule out of repair priority: each rule's records form one consecutive group, and a rule whose pass changed nothing has no group;
- have a `before` range that is empty, out of the pass input's bounds, or divides a UTF-8 scalar;
- are not strictly ascending within their pass, or overlap or touch the previous record's range: adjacent edits of one pass are one record;
- replace bytes with the same bytes;
- reconstruct anything other than the accepted text.

Replay checks reconstruction, not authorization. Anyone can write a ledger that turns a given input into a given output, including one that names the wrong rule or the wrong source. To establish that every edit was authorized and recorded and that the structural checks and guards passed, evaluate the original input independently under the same policy and edition within sufficient caps, with the original encoded input and its ingress, and require a pass with the same accepted text and an identical complete ledger, every `source` and `surviving` included.

An independent evaluation takes its Unicode data from the edition the policy names and from nowhere else. For `u18.0r1` that is the 24 files its manifest lists, each with its SHA-256, which the manifest digest `89a772f732d54cee75484d0534adf822bf7bac1f7a8fbeddde61163a6c9f86de` identifies together; the edition vector holds the manifest. The files are in the source repository at the release's commit, beside their [input list](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS), and [Unicode inputs](../tools/README.md) says where each came from upstream; check each file against its hash.

The Unicode tables a platform carries, such as Python's `unicodedata`, ICU's or a browser's, belong to another edition and can contradict a genuine ledger: a table older than Unicode 18 counts a character that Unicode 18 assigned as unassigned, so under a policy that rejects `unassigned` it refuses a text the edition accepts. Agreement under another edition's tables establishes nothing, and disagreement under them contradicts nothing. Without the edition's data or a reference record, a verifier can report only that a ledger reconstructs the output, not that the policy authorized it.

The [semantic vectors](vectors/semantic-core-1.json) whose ids begin `edition-` hold results that older tables get wrong: U+088F, assigned in Unicode 17, passes `unassigned`; U+0B53 and U+A7DD, assigned in Unicode 18, pass it too, one of them beside a repair; U+0B53 alone is a detached mark and with a base is one grapheme cluster. An evaluator that takes its tables from a platform fails them. The practical reference is another text-policy build that installs the same edition, such as a C, Python or JavaScript release package: admit the original input there and compare its record with the ledger under test. [Edition vector](vectors/vectors.json) · [Edition manifest](edition-manifest-1.md#u180r1)

For `repair(non-nfc)`, decoded `"e\u{0301}"` has the pass-input range `[0,3)` and the replacement `"\u{00E9}"` in every input form. Its `source` is `[0,3)` bytes for UTF-8, `[0,2)` code units for native UTF-16, and `[2,6)` bytes for UTF-16LE after a consumed byte-order mark. [Ingress and source coordinates](#ingress-and-source-coordinates)

### Repair priority

The catalogue fixes each repairable rule's repair priority. Read the list from first to last and run one pass for each rule the policy repairs. Run the candidate guards after the preliminary passes, and the NFC pass if the policy repairs `non-nfc` and the candidate passes its guards.

Each pass finds its elementary edits against its own immutable input, as the list defines them. These elementary edits, not the coalesced records, are the pass's correspondence between its input and output: a verifier that derives `source` or `surviving` re-derives them from the rule's definition, since the ledger does not carry them.

Hard-break scalars are U+000A–U+000D (LF through CR), U+0085, U+2028 and U+2029. Horizontal whitespace is `White_Space` in the selected edition excluding those scalars.

1. **`cr`** (impact `spelling`): Each CRLF pair, and each lone CR, becomes one LF.
2. **`controls-except-lf`** (impact `layout`): Each U+0009 CHARACTER TABULATION becomes one U+0020. The rule's other matches have no repair: the candidate guards check `controls-except-lf` when the policy repairs it, as for a rejected rule, so they refuse at the candidate, and its output check is that of a rejected rule.
3. **`soft-hyphens`** (impact `layout`): Delete each U+00AD.
4. **`direction-marks`** (impact `layout`): Delete each U+200E, U+200F and U+061C.
5. **`paste-debris`** (impact `layout`):
   - **U+FEFF.** Delete a U+FEFF that is the first scalar of the pass input, when the pass input starts at the decoded input's start (no earlier pass edited the input's first scalar) and ingress consumed no signature; any other U+FEFF is text.
   - **U+2060.** Delete each U+2060 that is neither in word-joining context nor directly between two Hangul compatibility jamo (U+3131 to U+318E): a U+2060 is in word-joining context when the scalars directly before and after it are neither `White_Space` nor `Default_Ignorable_Code_Point`, the one after it is no combining mark (`Mn`, `Mc`, `Me`), and they are not two Hangul compatibility jamo; or when it is either U+2060 of a complete bracket U+2060 U+2009 U+2060 whose scalar before the first joiner is neither `White_Space` nor `Default_Ignorable_Code_Point` and whose scalar after the second is neither `White_Space`, `Default_Ignorable_Code_Point` nor a combining mark.
   - **U+200B.** For U+200B, take the maximal run of U+200B and U+2060 around it: when the scalar before the run and the scalar after it make a word break, a Southeast Asian (`Thai`, `Khmr`, `Laoo`, `Mymr`) letter or mark before and a Southeast Asian letter after, or two letters of `Hani`, `Hira` or `Kana` of which at least one is `Hira` or `Kana`, or are two Hangul compatibility jamo, keep the run's first U+200B and delete every other; otherwise delete every U+200B of the run. A U+200B whose run stands between a virama (`Canonical_Combining_Class=9`) and a letter of a script the virama belongs to is neither kept as a break nor deleted: it stays, and `invisibles` refuses it.
   - **U+200C.** Delete each U+200C that no combining mark directly follows where, skipping combining marks, U+2060, U+200B and U+200C, the nearest scalar on either side is `White_Space` or punctuation (`P*`) or the pass input ends, except one whose nearest scalar before it other than U+200C is a U+200D directly after a virama, a Malayalam chillu (U+0D54 to U+0D56, U+0D7A to U+0D7F), an Ol Chiki letter, or a Sinhala dependent vowel sign (U+0DCF–U+0DD4, U+0DD6, U+0DD8–U+0DDF, U+0DF2 or U+0DF3) after a Sinhala letter: those spellings are unresolved, and `invisibles` refuses them.
   - **Repeated direction marks and soft hyphens.** Delete each U+200E, U+200F, U+061C and U+00AD whose nearest scalar before it, skipping U+200B and U+2060, is the same scalar, so a run of one direction mark or of soft hyphens keeps its first; a run of different direction marks stays as written.
   - Both tests read the pass input without a U+FEFF the pass deletes. Any other scalar is a neighbour, including a U+FEFF the pass keeps, a U+00AD or a direction mark that no earlier pass removed.
6. **`word-joiners`** (impact `layout`): Delete each U+2060 in word-joining context.
7. **`space-variants`** (impact `layout`): Each matched scalar becomes one U+0020. A U+00A0 directly before a combining mark (`Mn`, `Mc`, `Me`) is that mark's base, where The Unicode Standard shows a mark alone, and does not match.
8. **`ideographic-space`** (impact `layout`): Each matched U+3000 becomes one U+0020.
9. **`hyphen-variants`** (impact `layout`): Each matched scalar becomes one U+002D.
10. **`line-end-whitespace`** (impact `discarded_whitespace`): Delete each maximal run of horizontal spaces (U+0009 CHARACTER TABULATION and every `General_Category=Zs` scalar in the edition except U+1680 OGHAM SPACE MARK) immediately before a hard-break scalar or the end of the pass input.
11. **`outer-whitespace`** (impact `discarded_whitespace`): Delete the initial and the final run of edge whitespace (U+0009, U+000A, U+000D and every `General_Category=Zs` scalar in the edition except U+1680 OGHAM SPACE MARK). An input made solely of those characters is one run. A U+00A0 directly before a combining mark is that mark's base and ends the initial run.
12. **`repeated-spaces`** (impact `discarded_whitespace`): Each maximal run of two or more horizontal whitespace scalars, every one U+0009 or a `General_Category=Zs` scalar other than U+1680 OGHAM SPACE MARK, becomes one U+3000 IDEOGRAPHIC SPACE when every scalar of the run is U+3000, and one U+0020 otherwise. The run is one elementary edit. A run with any other scalar stays, for the rules that refuse that scalar. A U+00A0 directly before a combining mark is that mark's base, not part of a run.
13. **`latin-ligatures`** (impact `spelling`): Each matched scalar becomes the letters of its full compatibility decomposition: U+FB00 to U+FB06 become `ff`, `fi`, `fl`, `ffi`, `ffl`, `st` and `st`.
14. **`apostrophe-variants`** (impact `spelling`): Each matched scalar, U+00B4 ACUTE ACCENT or U+1FFD GREEK OXIA between two letters, becomes one U+2019 RIGHT SINGLE QUOTATION MARK. The scalar after it is a letter (`General_Category` `L*`), and so is the nearest scalar before it that is not a combining mark (`Mn`, `Mc`, `Me`), so marks attached to the first letter count as part of it. NFC composes a letter and its marks into a letter and decomposes a letter into a letter and marks, and U+1FFD is the one scalar whose NFC is U+00B4, so the NFC pass after it can neither make nor undo a match.
15. **`non-nfc`** (impact `spelling`): Each changed normalization segment becomes its NFC. [NFC records](#nfc-records)

Four of these fifteen repairable rules delete default-ignorable or format (`Cf`) characters: `soft-hyphens` (deletes U+00AD), `direction-marks` (deletes U+200E, U+200F and U+061C), `paste-debris` (deletes a leading U+FEFF, stray U+2060, stray or repeated U+200B, stray U+200C and repeated U+00AD, U+200E, U+200F and U+061C) and `word-joiners` (deletes U+2060). The other eleven substitute characters (`cr`, `controls-except-lf`, `space-variants`, `ideographic-space`, `hyphen-variants`, `latin-ligatures`, `apostrophe-variants`, `non-nfc`) or trim `White_Space` (`line-end-whitespace`, `outer-whitespace`, `repeated-spaces`), which is disjoint from `Cf` and `Default_Ignorable_Code_Point`. The builder option `refuse_hidden_deletions` (`tp_policy_builder_refuse_hidden_deletions` in C, `refuse_hidden_deletions=True` in Python, `refuseHiddenDeletions: true` in JavaScript, `--refuse-hidden-deletions` in `text-inspect`) turns only those four rules from `repair` into `reject` when currently set to `repair`, leaving the other eleven repairs unchanged.

### Boundaries and structural checks

Apply a pass's elementary edits in ascending input order, copying untouched text between them and after the last. Coalesce each maximal chain of the pass's elementary edits whose input ranges touch, each starting where the previous one ends, into one record: its `before` spans the whole chain and its `replacement` is the concatenation in input order. Edits with untouched text between them stay separate records. Structural checks and the correspondence use the elementary edits.

For paste, word-joiner, direction-mark, variant, ligature and whitespace repairs, require default extended grapheme boundary status to agree at every scalar boundary of each nonempty unchanged run, including both edges. At a deletion both unchanged edges can map to the same output position. A deletion whose first scalar is a grapheme extender (`Extend` or `SpacingMark`) shortens the cluster before it, so at the end of the run before such a deletion a boundary in the output also agrees with no boundary in the input. The run after the deletion is compared as usual. The boundary directly before a U+200C ZERO WIDTH NON-JOINER is not compared: the non-joiner acts on the characters on either side of it whichever cluster holds it, so a tab replaced or a soft hyphen deleted before it changes nothing a reader sees, and the passes after judge it where it lands. Compare in ascending input order. Each mismatch gives a `ChangesGraphemeSegmentation` conflict whose evidence is the input range of the cluster around it: the output cluster mapped back where the input had a boundary, otherwise the input cluster. A mismatch inside the evidence of a conflict already given adds none. CRLF and CR are already whole line-break clusters, and NFC preserves grapheme boundaries under canonical equivalence, so both passes are exempt from the run comparison. [UAX #29 revision 49](https://www.unicode.org/reports/tr29/tr29-49.html)

Line-end trimming first examines each line's final grapheme cluster for an attached non-whitespace scalar after a horizontal run that began at a grapheme boundary. Such a final cluster gives `ChangesGraphemeSegmentation` even if the run alone would escape the line-end matcher. Test each run with the segmentation state from before its first whitespace scalar. If the following scalar joins the previous cluster under that state, the evidence includes that preceding cluster and the suffix from the attached scalar. Otherwise the evidence starts at the final cluster. A subsequent cluster start clears the pending preflight conflict, and a hard break or end of field finalizes it, so each line gives at most one. When the preflight finds a conflict, the pass's conflicts are those of the preflight and the boundary comparison does not run.

### NFC records

The NFC pass records the edit it actually makes, segment by segment, with no trimming of unchanged text at a segment's edges. Its record boundaries follow from three rules.

1. **Segments.** Split the pass input before every scalar, other than the first, whose `Canonical_Combining_Class` is 0 and whose `NFC_Quick_Check` is `Yes` in the edition. Text ends the last segment, and empty input has none. Zero-class `Maybe` scalars such as Hangul vowel and trailing jamo do not split a segment, and a leading run of non-starters belongs to the first segment.
2. **Edits.** Normalize each segment to NFC (canonical decomposition, canonical ordering and canonical composition, including algorithmic Hangul) under the edition. A segment whose NFC differs from it is one elementary edit: its whole input range becomes its whole NFC, unchanged edges included.
3. **Records.** Coalesce as in every pass: changed segments that touch, with no unchanged segment between them, form one record, whose replacement is the concatenation of their NFC forms.

For correspondence, each elementary edit has common edges: its longest common scalar prefix with its NFC, and then the longest common scalar suffix of what remains on both sides. The common edges stay in the record's `before` and `replacement`, and they correspond scalar for scalar, as untouched text does. The rest of the segment, the changed block, corresponds to the rest of its NFC as one block.

For example, `"q\u{0315}\u{0300}\u{0345}"` is one segment whose NFC `"q\u{0300}\u{0315}\u{0345}"` reorders combining classes 232 and 230. Its record covers `[0,7)` with the whole NFC as replacement; `q` and U+0345 are its common edges, and `[1,5)` is its changed block. `"x\u{0315}\u{0300}y\u{0315}\u{0300}"` has two changed segments that touch, so its one record covers `[0,10)` and is replaced by `"x\u{0300}\u{0315}\u{1EF3}\u{0315}"`. [UAX #15 revision 58](https://www.unicode.org/reports/tr15/tr15-58.html)

The boundaries are those of the operation the rule authorizes, not a minimal difference: a client that wants a smaller highlighted region can compute one for display from the record. Replay alone cannot tell this ledger from another that reaches the same output, so the boundaries are normative.

### Provenance and surviving spans

**Source.** To attribute a record's `before` range, walk it back through the earlier passes that changed the text, last first, keeping a set of ascending ranges. Through each pass, using its elementary edits:

- a part of a range in untouched text, including the common edges of an NFC edit, maps to the same bytes of the pass input;
- an edit, or for NFC its changed block, whose output intersects the range maps to its whole input range, and if the range covers only part of that output the attribution becomes approximate;
- an edit with empty output, a deletion, contributes nothing: deleted text strictly inside the range leaves a hole, and deleted text at either edge of the range is left out;
- ranges that touch or overlap merge.

Then map every range through the ingress map into the original's units ([Coordinate units](#coordinate-units)). An approximate attribution is `Covering` from the first start to the last end. Otherwise one range is `Exact` and several are `Disjoint`. With the repairs of this catalogue, every elementary edit before NFC produces at most one byte and NFC is the last pass, so no record's `source` is `Covering`. Violation locations follow the same walk from their stage's text.

**Survival.** Track one mark per record. The record marks every byte of its replacement in its pass output, common NFC edges included, even where they already carry an earlier record's mark. Carry marks forward through each later pass: a marked byte in untouched text or a common NFC edge keeps its mark at its new position, and a marked byte inside a later edit's input loses it. After the last pass, the record's `surviving` is the range of its marked bytes in the accepted text when they form one nonempty contiguous range, bytes brought together by a later deletion counting as contiguous; otherwise it is absent. Convert the range to the accepted value's units ([Coordinate units](#coordinate-units)).

Two records can therefore mark the same output bytes. With `space-variants` and `non-nfc` repaired, `"\u{2002}\u{0315}\u{0300}"` becomes `" \u{0300}\u{0315}"`. The space replacement survives on the NFC record's common prefix at `[0,1)`, and the NFC record's own range is `[0,5)`, so both records mark the leading space.

### This implementation

None of this is part of the contract. Each pass streams its records into the ledger as it writes its output; a record is stored in 36 bytes with 32-bit offsets, its replacement lives in its pass's text, and a disjoint source's ranges live in one list shared by the ledger. A record that joins several elementary edits, or an NFC edit with common edges, keeps them as runs of identical edits until the ledger is finished, then drops them. `Repair` borrows all of this, so reading a ledger allocates nothing. Coalescing keeps a run of 10,000 consecutive CRs to one record, while 10,000 repetitions of `"a\r"` need 10,000 records. [The default storage cap](../docs/guarantees.md#enforced-limits) · [The densest need measured](../docs/guarantees.md#measured-costs)

## Worked ledgers

Each table is the ledger `text-inspect --format json --detail` reports, and all but one are also semantic vectors, named after the table. `P` and `L` are as in the refusal cases. All ranges count UTF-8 bytes. `before` counts from the start of that pass's input. In the source column `E` means `Exact` and `D` `Disjoint`; a dash means no `surviving` range.

**`P`, `"a\u{200B}\r \n"` → `"a\n\n"`.** The line-end deletion measures its range after the paste deletion. Vector `ledger-1-prose-zwsp-cr-space-lf`.

| Rule | `before` | `replacement` | `source` | `surviving` |
| --- | --- | --- | --- | --- |
| `cr` | `[4,5)` | `"\n"` | E `[4,5)` | `[1,2)` |
| `paste-debris` | `[1,4)` | `""` | E `[1,4)` | — |
| `line-end-whitespace` | `[2,3)` | `""` | E `[5,6)` | — |

**`L`, `"\t\u{00A0}a\u{2010}e\u{0301} \r\n"` → `"a-\u{00E9}"`.** Edge trimming consumes the converted tab, space and line break. Vector `ledger-2-label-tab-nbsp-hyphen-nfd-space-crlf`.

| Rule | `before` | `replacement` | `source` | `surviving` |
| --- | --- | --- | --- | --- |
| `cr` | `[11,13)` | `"\n"` | E `[11,13)` | — |
| `controls-except-lf` | `[0,1)` | `" "` | E `[0,1)` | — |
| `space-variants` | `[1,3)` | `" "` | E `[1,3)` | — |
| `hyphen-variants` | `[3,6)` | `"-"` | E `[4,7)` | `[1,2)` |
| `outer-whitespace` | `[0,2)` | `""` | E `[0,3)` | — |
| `outer-whitespace` | `[7,9)` | `""` | E `[10,13)` | — |
| `non-nfc` | `[2,5)` | `"\u{00E9}"` | E `[7,10)` | `[2,4)` |

**`P`, `"a\u{00A0}\u{200B}\u{2009}\r"` → `"a\n"`.** The paste deletion leaves both spaces in one run for line-end trimming, so that record's source has a hole where U+200B was. Vector `ledger-3-prose-nbsp-zwsp-thinsp-cr`.

| Rule | `before` | `replacement` | `source` | `surviving` |
| --- | --- | --- | --- | --- |
| `cr` | `[9,10)` | `"\n"` | E `[9,10)` | `[1,2)` |
| `paste-debris` | `[3,6)` | `""` | E `[3,6)` | — |
| `line-end-whitespace` | `[1,6)` | `""` | D `[1,3)`, `[6,9)` | — |

**`L`, `"\r\u{200B} \ta\u{00A0}"` → `"a"`.** Both edge runs contain results of earlier edits. The leading run's source leaves out the deleted U+200B. Vector `ledger-4-label-cr-zwsp-sp-tab-a-nbsp`.

| Rule | `before` | `replacement` | `source` | `surviving` |
| --- | --- | --- | --- | --- |
| `cr` | `[0,1)` | `"\n"` | E `[0,1)` | — |
| `controls-except-lf` | `[5,6)` | `" "` | E `[5,6)` | — |
| `paste-debris` | `[1,4)` | `""` | E `[1,4)` | — |
| `space-variants` | `[4,6)` | `" "` | E `[7,9)` | — |
| `outer-whitespace` | `[0,3)` | `""` | D `[0,1)`, `[4,6)` | — |
| `outer-whitespace` | `[4,5)` | `""` | E `[7,9)` | — |

**`P`, `"a\u{00A0}\r \u{202F}\r\n"` → `"a\n\n"`.** Two lines lose their trailing spaces. The two CR matches are separate records, since text lies between them. Vector `ledger-5-prose-two-lines-nbsp-narrownbsp`.

| Rule | `before` | `replacement` | `source` | `surviving` |
| --- | --- | --- | --- | --- |
| `cr` | `[3,4)` | `"\n"` | E `[3,4)` | `[1,2)` |
| `cr` | `[8,10)` | `"\n"` | E `[8,10)` | `[2,3)` |
| `line-end-whitespace` | `[1,3)` | `""` | E `[1,3)` | — |
| `line-end-whitespace` | `[4,8)` | `""` | E `[4,8)` | — |

**`-E space-variants -E outer-whitespace`, `"\u{00A0}\u{2009}"` → `""`.** Two adjacent substitutions coalesce. All-whitespace trimming consumes the whole replacement in the later pass. Vector `ledger-6-space-variants-and-outer-all-ws`.

| Rule | `before` | `replacement` | `source` | `surviving` |
| --- | --- | --- | --- | --- |
| `space-variants` | `[0,5)` | `"  "` | E `[0,5)` | — |
| `outer-whitespace` | `[0,2)` | `""` | E `[0,5)` | — |

**`-E space-variants -E non-nfc`, `"\u{00A0}\u{2009}\u{0315}\u{0300}"` → `"  \u{0300}\u{0315}"`.** The correspondence uses elementary edits: the NFC segment starts at the second space, which maps back to U+2009 alone, so the NFC record's source is exact. Through the coalesced record `[0,5)` it would have been `Covering([0,9))`.

| Rule | `before` | `replacement` | `source` | `surviving` |
| --- | --- | --- | --- | --- |
| `space-variants` | `[0,5)` | `"  "` | E `[0,5)` | `[0,2)` |
| `non-nfc` | `[1,6)` | `" \u{0300}\u{0315}"` | E `[2,9)` | `[1,6)` |

**`-E non-nfc`, `"q\u{0315}\u{0300}\u{0345}"` → `"q\u{0300}\u{0315}\u{0345}"`.** The record keeps the unchanged `q` and U+0345. Vector `ledger-7-nfc-reorder-common-edges`.

| Rule | `before` | `replacement` | `source` | `surviving` |
| --- | --- | --- | --- | --- |
| `non-nfc` | `[0,7)` | `"q\u{0300}\u{0315}\u{0345}"` | E `[0,7)` | `[0,7)` |

**`P`, `"e\u{0301}e\u{0301}"` → `"\u{00E9}\u{00E9}"`.** Two adjacent changed NFC segments make one record. Vector `ledger-8-prose-adjacent-nfc-segments`.

| Rule | `before` | `replacement` | `source` | `surviving` |
| --- | --- | --- | --- | --- |
| `non-nfc` | `[0,6)` | `"\u{00E9}\u{00E9}"` | E `[0,6)` | `[0,4)` |

**`-E space-variants -E non-nfc`, `"\u{2002}\u{0315}\u{0300}"` → `" \u{0300}\u{0315}"`.** The space replacement survives on the NFC record's common prefix. A U+00A0 in place of the U+2002 would be the marks' base and stay. Vector `ledger-overlapping-nfc-common-prefix`.

| Rule | `before` | `replacement` | `source` | `surviving` |
| --- | --- | --- | --- | --- |
| `space-variants` | `[0,3)` | `" "` | E `[0,3)` | `[0,1)` |
| `non-nfc` | `[0,5)` | `" \u{0300}\u{0315}"` | E `[0,7)` | `[0,5)` |

## Idempotence

Only the preset rule maps (`prose`, `label`, `source`) guarantee idempotence, with any repertoire, limits and BOM mode. `source` repairs nothing, so its accepted text is its decoded input, after any consumed signature. Within sufficient caps, re-entering their accepted output as decoded text under the same policy passes with identical output and an empty repair ledger.

An unrestricted policy with only `line-end-whitespace=repair` accepts `"a \u{0301} \n"` as `"a \u{0301}\n"`. The last space starts a new cluster and clears the pending preflight conflict on the first pass. Trimming it leaves the space with the attached acute accent at the line end, and the second pass refuses with `ChangesGraphemeSegmentation`. Unrestricted `prose` refuses `"a \u{0301} \n"`, as well as non-mark grapheme extenders after whitespace or start-of-field such as `" \u{0E33}\u{3000}"`, `"a \u{0EB3} \nb"`, `"a \u{FF9E} \n"` and `"\u{00A0}\u{1F3FB}\u{2009}"`, on the first pass via `detached-marks`, preserving idempotence.

`text-inspect` is not in the release packages: build it in a checkout of the source repository, as in [Executed refusal examples](#executed-refusal-examples), and run these from its root in a UTF-8 locale. The first command shows the accepted bytes in hex; the second feeds them back to the same policy, which refuses them.

```bash
set -o pipefail
printf '%b' 'a \u0301 \n' |
  target/debug/text-inspect --write --repair line-end-whitespace - 2>/dev/null |
  od -An -tx1
printf '%b' 'a \u0301 \n' |
  target/debug/text-inspect --write --repair line-end-whitespace - 2>/dev/null |
  target/debug/text-inspect --write --repair line-end-whitespace - 2>/dev/null
printf 'Exit status: %s\n' "$?"
```

```text
 61 20 cc 81 0a
Exit status: 1
```

## Declared field equivalences

The domain of each guarantee is pairs of accepted texts under one policy whose rule map is exactly the `prose`, `label` or `source` expansion, with any repertoire, limits and BOM mode, however it was built. All three presets promise completeness (equivalent inputs yield identical output bytes) and soundness (identical output bytes imply equivalent accepted inputs). A policy with any other rule map inherits neither equivalence guarantee, even when its rules are similar. These equivalences concern the stated field renderer.

Define the relation on decoded strings as follows. First parse a sequence of line bodies and break tokens, including empty bodies. Scan from left to right. An adjacent CRLF is one token. Each other hard-break scalar is its own token. Identify CRLF, CR and LF as the same break type. Parse once. A later deletion cannot fuse two break tokens.

In each body, first delete what the field's earlier passes delete: nothing for `prose`, and U+00AD for `label`. Decide every identification below on the body that results, before any of them:

- **U+FEFF.** Identify a U+FEFF that is the first scalar of the decoded text, with no signature consumed before it, with the empty spelling, and read the body without it below; every other U+FEFF stays distinct from empty.
- **U+2060.** Identify U+2060 with the empty spelling, except directly between two Hangul compatibility jamo (U+3131 to U+318E), and in `prose` when it is in word-joining context: the scalars directly before and after it are neither `White_Space` nor default ignorable, the one after it is no combining mark (`Mn`, `Mc`, `Me`), and they are not two Hangul compatibility jamo; or it is either U+2060 of a complete bracket U+2060 U+2009 U+2060 whose scalar before the first joiner and scalar after the second are such scalars; a body edge is no such scalar.
- **U+200B.** For U+200B, take the maximal run of U+200B and U+2060 around it: when the scalar before the run and the scalar after it make a word break, a Southeast Asian (`Thai`, `Khmr`, `Laoo`, `Mymr`) letter or mark before and a Southeast Asian letter after, or two letters of `Hani`, `Hira` or `Kana` of which at least one is `Hira` or `Kana`, or are two Hangul compatibility jamo, identify the run's U+200B with one U+200B; otherwise identify every U+200B of the run with the empty spelling.
- **U+200C.** Identify U+200C with the empty spelling when no combining mark directly follows it and, looking past combining marks, U+2060, U+200B and U+200C, the nearest scalar before it or the nearest scalar after it is `White_Space` or punctuation (`P*`), or no such scalar remains in the body; a body edge stands for a break token or the end of the text, both of which the repair treats as whitespace.
- **Repeated direction marks and soft hyphens.** Identify each U+200E, U+200F, U+061C and U+00AD whose nearest scalar before it, skipping U+200B and U+2060, is the same scalar with the empty spelling.
- **`label` substitutions.** In `label` bodies, also identify each of U+00A0 other than one directly before a combining mark (`Mn`, `Mc`, `Me`), U+2000–U+200A, U+202F and U+205F with U+0020 SPACE, and each U+3000 that `ideographic-space` matches, as defined above, deciding it after the U+FEFF, U+2060, U+200B and U+200C identifications above, each of U+2010 and U+2011 with U+002D, each of U+FB00–U+FB06 with the letters of its full compatibility decomposition (`ff`, `fi`, `fl`, `ffi`, `ffl`, `st`, `st`), and each U+00B4 or U+1FFD between two letters, as [`apostrophe-variants`](#repair-priority) defines it, with U+2019, deciding it after every identification above.

Apply the field's renderer equation below to the parsed structure after those substitutions. Compare the remaining structure by break type and compare corresponding bodies by Unicode canonical equivalence, meaning equality of their canonical decompositions in the edition. This definition uses neither admission decisions nor repaired output.

- **`prose`.** The trailing run of horizontal spaces (U+0009 CHARACTER TABULATION and `General_Category=Zs` except U+1680 OGHAM SPACE MARK) in every body is equivalent to empty. Leading whitespace in a body that contains later non-whitespace, interior whitespace, controls and separators (U+000B, U+000C, U+0085, U+1680, U+2028, U+2029) at line ends, and all break tokens remain significant. The first U+00AD of a run, the space variants and the hyphen variants stay distinct. A U+2060 in word-joining context or between two jamo, one U+200B for each run at a word break or between two jamo, and U+200C that the rule above keeps, stay distinct from empty.
- **`source`.** Equivalence is byte identity of the decoded text: the preset repairs nothing, so two accepted texts give the same output exactly when they are the same text.
- **`label`.** A maximal initial or final run of edge whitespace (U+0009, U+000A, U+000D and `General_Category=Zs` except U+1680 OGHAM SPACE MARK, after `cr` and `space-variants` identifications) in the whole structure is equivalent to empty. Parsed CR and LF tokens count as edge whitespace; controls and separators (U+000B, U+000C, U+0085, U+1680, U+2028, U+2029) do not. A label made solely of those characters is equivalent to the empty label. In what remains, U+0009 is equivalent to U+0020 SPACE, and each run of two or more scalars, every one U+0009 or `General_Category=Zs` other than U+1680, is equivalent to one U+0020, or to one U+3000 IDEOGRAPHIC SPACE when every scalar of the run is U+3000. A U+00A0 directly before a combining mark is that mark's base: it ends an initial run and belongs to no run. An interior break is grounds for refusal. One U+200B for each run at a word break or between two jamo, a U+2060 between two jamo, and U+200C that the rule above keeps, stay distinct from empty; every other U+2060 is empty.

Each pair below gives the stated result with `text-inspect --write` under both `latin-text` and `any`, except where the explanation names a refusal. Here **Both** means `prose` and `label` (`source` repairs nothing, so distinct accepted texts are never equivalent).

- **Both**: `"a\u{200B}b"` and `"ab"`: Yes. U+200B is declared paste debris.
- **Both**: `"a\u{200C} b"` and `"a b"`: Yes. U+200C beside a space is declared paste debris.
- **Both**: `"\u{1781}\u{200B}\u{200B}\u{1782}"` and `"\u{1781}\u{200B}\u{1782}"`: Yes. A run of U+200B at a Khmer word break is one break. Both pass with `any`; `latin-text` refuses both.
- **Prose**: `"base\u{2060}+delta"` and `"base+delta"`: No. Prose keeps a word joiner between two visible characters.
- **Label**: `"base\u{2060}+delta"` and `"base+delta"`: Yes. A label removes the word joiner.
- **Both**: `"a\u{2060} b"` and `"a b"`: Yes. A word joiner beside a space is declared paste debris.
- **Both**: `"\u{FEFF}ab"` and `"ab"`: Yes. A byte-order mark that starts the text is declared paste debris, a signature a paste brought along.
- **Both**: `"a\u{FEFF}b"` and `"ab"`: Both refuse `"a\u{FEFF}b"`. A byte-order mark inside the text is no paste debris: it can be an old no-break space or the signature of a joined file.
- **Prose**: `"a\u{2060}\u{2009}\u{2060}b"` and `"a\u{2009}b"`: No. Prose keeps the word joiners that bracket a thin space.
- **Label**: `"a\u{2060}\u{2009}\u{2060}b"` and `"a b"`: Yes. A label removes both joiners and spells the thin space as SPACE.
- **Both**: `"\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}"` and the same text without U+200C: No. Between two Arabic-script letters U+200C changes shaping. Both pass with `any`; `latin-text` refuses both.
- **Both**: `"caf\u{00E9}"` and `"cafe\u{0301}"`: Yes. Canonically equivalent.
- **Label**: `"a\u{2011}b"` and `"a-b"`: Yes. A label spells the listed hyphen as a hyphen-minus.
- **Prose**: `"a\u{2011}b"` and `"a-b"`: No. Prose keeps the nonbreaking hyphen.
- **Prose**: `"hand\u{00AD}book"` and `"handbook"`: No. Prose keeps the soft hyphen.
- **Label**: `"hand\u{00AD}book"` and `"handbook"`: Yes. A label removes the soft hyphen.
- **Label**: `"\u{FB02}ow"` and `"flow"`: Yes. A label spells a Latin ligature as its letters.
- **Prose**: `"\u{FB02}ow"` and `"flow"`: No. Prose keeps the ligature.
- **Label**: `"don\u{00B4}t"` and `"don\u{2019}t"`: Yes. A label spells an acute accent between two letters as an apostrophe.
- **Prose**: `"don\u{00B4}t"` and `"don\u{2019}t"`: No. Prose keeps the accent, and `latin-text` refuses it.
- **Prose**: `"a\r \nb"` and `"a\n\nb"`: Yes. The middle body loses its trailing SPACE and two breaks remain.
- **Prose**: `"a\r \nb"` and `"a\r\nb"`: No. The second spelling has one CRLF token.
- **Prose**: `"a\r\u{200B}\nb"` and `"a\n\nb"`: Yes. Deleting the body between two breaks leaves two breaks.
- **Prose**: `" a"` and `"a"`: No. Indentation stays significant.
- **Prose**: `"a  b"` and `"a b"`: No. Interior spacing stays significant.
- **Label**: `"\t a\u{00A0}b\r\n"` and `"a b"`: Yes. Edge whitespace is discarded and the interior spelling is SPACE.
- **Label**: `"a b"` and `"ab"`: No. Interior SPACE stays significant.
- **Label**: `"a  b"` and `"a b"`: Yes. A one-line display shows the run as one space.
- **Label**: `"a\tb"` and `"a b"`: Yes. A one-line display shows the tab as one space.
- **Prose**: `"a\tb"` and `"a b"`: No. Prose keeps the tab.

The accepted-domain restriction matters. For example `"\u{212A}"` and `"K"` are canonically equivalent, but the Latin source-spelling guard rejects the former. Structural conflicts can also exclude a spelling, as with `"a\u{200B}\u{0301}"` and `"a\u{0301}"`. [Field rendering assumptions and rules](../docs/policies.md)
