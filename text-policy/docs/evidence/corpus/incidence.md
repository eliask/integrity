# Rule incidence in multilingual text

In 7,976 edited sentences in eight languages, most rules match nothing or match real defects, and readers see the same: `prose@1` with any writing system refuses 12 sentences and the browser extension warns for 22, each for a defect in the source text such as an accent with no letter to attach to. 3% of Persian sentences contain a zero-width non-joiner beside a space or punctuation, which `invisibles@1` and `paste-debris@1` both match as paste debris and the paste-debris repair deletes. Keep `non-nfc@1` a repair, since 30% of Yoruba and 9% of Hindi sentences are not in NFC.

## What was counted

Each sentence of the [FLORES-200](https://github.com/facebookresearch/flores/blob/a6c830c6e1051fb4ac1a44b32358f00463f332bd/flores200/README.md) dev split is one sample, 997 per language. Inspection counts every completed match of every rule's matcher against the original sentence, with no repairs and no policy. A count therefore says what the text contains, not what a field would refuse, and overlapping rules each count their own matches. [What fields decide](#what-fields-decide) and [what the extension shows](#what-the-extension-shows) follow the incidence tables. The `exempt/` rows count format characters that `invisibles@1` passes because of their context, such as a zero-width non-joiner between Persian letters. A non-joiner beside a space or punctuation counts under `rule/invisibles@1` and `rule/paste-debris@1` instead, as other paste debris does. Each `repertoire/` row counts what the repertoire matcher reports with exactly that one pack selected. [Inspection facts](../../inspector.md#count-what-texts-contain)

The tables give sentences with at least one match per thousand sentences, then matches per million scalars. A scalar is one Unicode code point other than a surrogate. The complete aggregate, with exact counts and both rates for every feature and language, is in [incidence.tsv](incidence.tsv).

FLORES sentences are professional translations of the same 997 English sentences, so they show ordinary edited writing and say little about text damaged by copying and pasting. The corpus has no labels: whether each match deserved a warning comes from reading every flagged context, as described under each finding.

## Findings

**Persian zero-width non-joiners.** The Persian sentences contain 1,712 U+200C ZERO WIDTH NON-JOINER. `invisibles@1` passes the 1,675 in 713 sentences that sit between two Persian letters. 9 of those follow a letter that never joins to the left, mostly REH (U+0631), before the plural suffix spelled U+0647 U+0627, which is standard Persian spelling. The other 37, in 34 sentences (3%), sit beside a space or punctuation, where they cannot affect display: 33 directly before a space, mostly after the Arabic comma (U+060C) or after the tanwin mark U+064B, and 4 at the start of a word. `invisibles@1` and `paste-debris@1` both match these 37, and the paste-debris repair deletes them. A policy that refuses `invisibles@1` without that repair refuses the 34 sentences, as `source@1` does. `detached-marks@1` does not match them: a non-joiner is a format character, not a combining mark. Under `prose@1` with an unrestricted repertoire, the repair removes them, and with them every `invisibles@1` match, before the guard checks the text.

**Mixed-script words.** `mixed-script-words@1` matches one Persian sentence, in which a Latin "i" replaces the final YEH (U+06CC) of a word: a real substitution of the kind the rule exists for. `label@1` refuses that sentence; `prose@1`, which leaves the rule out, accepts it. It matches nothing in Thai, where the Latin abbreviation "wfh" sits inside a clause written without spaces, or in Arabic, where a Latin name follows the prefix LAM (U+0644) and TATWEEL (U+0640), which is ordinary Arabic typography. A word ends at tatweel after a cursive letter such as LAM, and where a script written without spaces between words meets another script, unless those letters sit inside a word of one other script.

**Normalization.** `non-nfc@1` matched 297 Yoruba sentences (30%), with 1,985 segments that spell a tone mark or the dot below as a separate combining character, such as n followed by U+0300 COMBINING GRAVE ACCENT. It matched 90 Hindi sentences (9%). Of their 131 segments, 129 use a precomposed nukta letter such as U+095E DEVANAGARI LETTER FA, which NFC decomposes, and 2 type the nukta after the virama. In Arabic it matched 10 sentences that type SHADDA (U+0651) before FATHA or KASRA, the reverse of canonical order. These are ordinary spellings, and both field profiles repair this rule rather than refuse it.

**Writing-system packs.** `latin-text@1` refuses 791 Yoruba sentences (79%), whose letters with a dot below and a tone mark are outside its spellings. It refuses no French sentence: every pack admits the U+00A0 NO-BREAK SPACE and U+2009 THIN SPACE that French typography puts inside guillemets, before colons, semicolons and units, and between digit groups. `space-variants@1` matches those 263 spaces in 146 sentences. `east-asian-text@1` refuses 111 Japanese sentences (11%), all for Latin letters such as HIV, which a field allowing both packs accepts: with `latin-text@1` as well, it refuses none. 103 Japanese sentences (10%) contain fullwidth forms, mostly the fullwidth parentheses U+FF08 and U+FF09 and the fullwidth tilde U+FF5E of ranges; `width-forms@1` matches them, and no preset selects that rule.

**Stray marks and spaces.** `detached-marks@1` found combining marks after a space or at the start of a sentence: 8 Yoruba sentences, 2 Arabic tanwin marks, 1 Hindi vowel sign and 1 Thai tone mark. These are typing errors in the source text, so the warnings are correct. 219 Thai sentences (22%) end in a space, as do 19 Arabic and 13 Hindi sentences. `repeated-spaces@1` found double spaces in English (1), French (4), Hindi (7) and Thai (1).

**Zero-width spaces.** Thai puts no character between words, and these sentences contain only 4 U+200B ZERO WIDTH SPACE. 2 sit between Thai words and pass. The other 2 come at the end of a sentence or before a space, and `invisibles@1` and `paste-debris@1` flag both. Hindi has 14 in 7 sentences, always as a pair after a space: debris, correctly flagged. This corpus cannot test the Thai word-break exception.

**No matches.** No sentence matched controls, bidirectional controls, tag characters, emoji, private-use or unassigned scalars, styled alphanumerics, line breaks, soft hyphens, hyphen variants, nonstandard separators, excessive marks or blank text. That is expected for edited translations. Real pasted text needs a different corpus.

## Incidence by language

Sentences with at least one match, per thousand sentences. A dot means none.

<!-- BEGIN TABLE: incidence -->
| Feature | `eng_Latn` | `fra_Latn` | `tha_Thai` | `pes_Arab` | `arb_Arab` | `jpn_Jpan` | `hin_Deva` | `yor_Latn` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Sentences | 997 | 997 | 997 | 997 | 997 | 997 | 997 | 997 |
| `rule/tag-payloads@1` | · | · | · | · | · | · | · | · |
| `rule/emoji@1` | · | · | · | · | · | · | · | · |
| `rule/bidi-controls@1` | · | · | · | · | · | · | · | · |
| `rule/direction-marks@1` | · | · | · | · | · | · | · | · |
| `rule/invisibles@1` | · | · | 2 | 34 | · | · | 7 | · |
| `rule/controls@1` | · | · | · | · | · | · | · | · |
| `rule/controls-except-tab-lf@1` | · | · | · | · | · | · | · | · |
| `rule/controls-except-lf@1` | · | · | · | · | · | · | · | · |
| `rule/styled-alphanumerics@1` | · | · | · | · | · | · | · | · |
| `rule/width-forms@1` | · | · | · | · | · | 103 | · | · |
| `rule/private-use@1` | · | · | · | · | · | · | · | · |
| `rule/unassigned@1` | · | · | · | · | · | · | · | · |
| `rule/object-replacements@1` | · | · | · | · | · | · | · | · |
| `rule/non-nfc@1` | · | · | · | · | 10 | · | 90 | 298 |
| `rule/cr@1` | · | · | · | · | · | · | · | · |
| `rule/line-breaks@1` | · | · | · | · | · | · | · | · |
| `rule/soft-hyphens@1` | · | · | · | · | · | · | · | · |
| `rule/paste-debris@1` | · | · | 2 | 34 | · | · | 7 | · |
| `rule/space-variants@1` | · | 146 | · | · | · | · | · | · |
| `rule/hyphen-variants@1` | · | · | · | · | · | · | · | · |
| `rule/nonstandard-separators@1` | · | · | · | · | · | · | · | · |
| `rule/line-end-whitespace@1` | · | 2 | 220 | · | 19 | · | 13 | · |
| `rule/outer-whitespace@1` | · | 2 | 220 | 3 | 19 | · | 16 | 2 |
| `rule/repeated-spaces@1` | 1 | 4 | 1 | · | · | · | 7 | · |
| `rule/detached-marks@1` | · | · | 1 | · | 2 | · | 1 | 8 |
| `rule/excessive-marks@1` | · | · | · | · | · | · | · | · |
| `rule/blank@1` | · | · | · | · | · | · | · | · |
| `rule/blank-substitutes@1` | · | · | · | · | · | · | · | · |
| `rule/mixed-script-words@1` | · | · | · | 1 | · | · | · | · |
| `rule/latin-ligatures@1` | · | · | · | · | · | · | · | · |
| `rule/word-joiners@1` | · | · | · | · | · | · | · | · |
| `rule/source-controls@1` | · | · | · | · | · | · | · | · |
| `repertoire/cyrillic-text@1` | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 |
| `repertoire/east-asian-text@1` | 1000 | 1000 | 1000 | 1000 | 1000 | 111 | 1000 | 1000 |
| `repertoire/greek-text@1` | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 |
| `repertoire/latin-text@1` | · | · | 1000 | 1000 | 1000 | 1000 | 1000 | 793 |
| `exempt/invisibles@1/virama-joiner` | · | · | · | · | · | · | 1 | · |
| `exempt/invisibles@1/joining-zwnj` | · | · | · | 715 | · | · | · | · |
| `exempt/invisibles@1/word-break-zwsp` | · | · | 1 | · | · | · | · | · |
| `exempt/invisibles@1/registered-variation` | · | · | · | · | · | · | · | · |
| `exempt/invisibles@1/emoji-sequence` | · | · | · | · | · | · | · | · |
| `exempt/invisibles@1/joining-form-zwj` | · | · | · | · | · | · | · | · |
| `exempt/invisibles@1/jamo-separator` | · | · | · | · | · | · | · | · |
| `exempt/invisibles@1/reordering-cgj` | · | · | · | · | · | · | · | · |
| `exempt/invisibles@1/meteg-joiner` | · | · | · | · | · | · | · | · |
| `exempt/invisibles@1/arabic-ligature-control` | · | · | · | · | · | · | · | · |
| `exempt/invisibles@1/indic-ligature-control` | · | · | · | · | · | · | · | · |
| `exempt/invisibles@1/vowel-separator` | · | · | · | · | · | · | · | · |
<!-- END TABLE: incidence -->

Matches per million scalars, for features with at least one match.

<!-- BEGIN TABLE: prevalence -->
| Feature | `eng_Latn` | `fra_Latn` | `tha_Thai` | `pes_Arab` | `arb_Arab` | `jpn_Jpan` | `hin_Deva` | `yor_Latn` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Scalars | 125194 | 148791 | 120487 | 119020 | 110593 | 54658 | 125383 | 122374 |
| `rule/invisibles@1` | · | · | 17 | 311 | · | · | 112 | · |
| `rule/width-forms@1` | · | · | · | · | · | 3897 | · | · |
| `rule/non-nfc@1` | · | · | · | · | 99 | · | 1045 | 16221 |
| `rule/paste-debris@1` | · | · | 17 | 311 | · | · | 112 | · |
| `rule/space-variants@1` | · | 1768 | · | · | · | · | · | · |
| `rule/line-end-whitespace@1` | · | 13 | 1818 | · | 172 | · | 104 | · |
| `rule/outer-whitespace@1` | · | 13 | 1818 | 25 | 172 | · | 136 | 16 |
| `rule/repeated-spaces@1` | 8 | 27 | 8 | · | · | · | 72 | · |
| `rule/detached-marks@1` | · | · | 8 | · | 18 | · | 8 | 74 |
| `rule/mixed-script-words@1` | · | · | · | 8 | · | · | · | · |
| `repertoire/cyrillic-text@1` | 809687 | 809726 | 753060 | 796925 | 805322 | 976069 | 480288 | 735459 |
| `repertoire/east-asian-text@1` | 809687 | 809726 | 753060 | 796925 | 805322 | 12038 | 480288 | 735459 |
| `repertoire/greek-text@1` | 809687 | 809726 | 753060 | 796925 | 805322 | 976069 | 480288 | 735459 |
| `repertoire/latin-text@1` | · | · | 732245 | 785271 | 802754 | 964031 | 478382 | 33675 |
| `exempt/invisibles@1/virama-joiner` | · | · | · | · | · | · | 8 | · |
| `exempt/invisibles@1/joining-zwnj` | · | · | · | 14073 | · | · | · | · |
| `exempt/invisibles@1/word-break-zwsp` | · | · | 17 | · | · | · | · | · |
<!-- END TABLE: prevalence -->

## Project fixtures

Sixty-one short texts written for this project test what rules do with mathematical typography, Braille, joining controls, words that change script and deliberately altered text. Each altered fixture adds one effect to ordinary text, such as a Cyrillic letter in a Latin word or a right-to-left override in a file name. The table gives each fixture's rule matches and exemptions, with counts above one in parentheses. [Fixture texts](../../../tools/corpus/fixtures/attention-1.jsonl)

`styled-alphanumerics@1` matches 10 of the 13 mathematical fixtures. The browser extension names a superscript or subscript digit, or a styled letter with no letter beside it, such as U+211D DOUBLE-STRUCK CAPITAL R or a mathematical italic x, without a warning. Of the maths fixtures it warns only for the ordinal 1ˢᵗ (U+02E2 U+1D57), whose two styled letters touch, and it warns for the mathematical bold a inside `altered/bold-letter`. The four `words/` fixtures match no rule, while the altered fixtures that hide a Cyrillic, Greek, Latin, Thai, Lao, Khmer or Myanmar letter in a word still match `mixed-script-words@1`, including inside Thai text, after tatweel and with tatweel on both sides of the inserted letter. The extension names the non-joiners in `joining/persian-comma`, `joining/persian-tanwin` and `joining/persian-word-start` without a warning, since beside a space or punctuation in Arabic-script text they change nothing visible, and warns for the one between Latin letters in `altered/latin-zwnj`. Two altered fixtures carry an effect that no rule matches: one mixes Latin and Arabic-Indic digits in a number and one contains U+FFFD REPLACEMENT CHARACTER. Each corresponds to a deferred mechanism in the [coverage audit](../../../coverage/u18.0.0-e18.0-cldr49-r1/audit.md#deferred). `width-forms@1` matches the word spelled in fullwidth letters, and `blank-substitutes@1` the Braille blank (U+2800) inside a Latin label, but not the one between Braille words. The extension still warns for the Braille blank in `braille/inside-latin`, and for the label of Braille blanks alone in `braille/blank-only`: its `review@1` classification judges U+2800 from the characters beside it, a blank substitute outside Braille text and nothing inside it, as in `braille/two-words`.

<!-- BEGIN TABLE: fixtures -->
| Fixture | Rule matches and exemptions |
| --- | --- |
| `maths/area-unit` | `styled-alphanumerics@1` (2) |
| `maths/mass-energy` | `styled-alphanumerics@1` |
| `maths/subscripts` | `styled-alphanumerics@1` (2) |
| `maths/water` | `styled-alphanumerics@1` |
| `maths/number-sets` | `styled-alphanumerics@1` (2) |
| `maths/fraction-degree` | none |
| `maths/bold-vector` | `styled-alphanumerics@1` |
| `maths/prime-minus` | `styled-alphanumerics@1` |
| `maths/inequality` | none |
| `maths/temperature` | none |
| `maths/exponent` | `styled-alphanumerics@1` |
| `maths/ordinal` | `styled-alphanumerics@1` (2) |
| `maths/italic-variable` | `styled-alphanumerics@1` |
| `braille/two-words` | none |
| `braille/blank-only` | `blank@1`, `blank-substitutes@1` |
| `braille/inside-latin` | `blank-substitutes@1` |
| `joining/persian-zwnj` | `exempt/invisibles@1/joining-zwnj` |
| `joining/persian-plural` | `exempt/invisibles@1/joining-zwnj` |
| `joining/hindi-zwj` | `exempt/invisibles@1/virama-joiner` |
| `joining/hindi-zwnj` | `exempt/invisibles@1/virama-joiner` |
| `joining/emoji-zwj` | `emoji@1`, `exempt/invisibles@1/emoji-sequence` |
| `joining/flag-tags` | `emoji@1`, `exempt/invisibles@1/emoji-sequence` (6) |
| `joining/thai-zwsp` | `exempt/invisibles@1/word-break-zwsp` |
| `joining/khmer-zwsp` | `exempt/invisibles@1/word-break-zwsp` |
| `joining/variation-pair` | `exempt/invisibles@1/registered-variation` (2) |
| `joining/persian-plural-reh` | `exempt/invisibles@1/joining-zwnj` |
| `joining/persian-comma` | `invisibles@1`, `paste-debris@1` |
| `joining/persian-tanwin` | `invisibles@1`, `paste-debris@1` |
| `joining/persian-word-start` | `invisibles@1`, `paste-debris@1` |
| `words/thai-latin` | none |
| `words/arabic-tatweel` | none |
| `words/chinese-greek` | none |
| `words/japanese-latin` | none |
| `altered/cyrillic-a` | `mixed-script-words@1` |
| `altered/zwsp-command` | `invisibles@1`, `paste-debris@1` |
| `altered/rlo-filename` | `bidi-controls@1`, `invisibles@1` |
| `altered/bell` | `controls@1`, `controls-except-tab-lf@1`, `controls-except-lf@1`, `source-controls@1` |
| `altered/mixed-digits` | none |
| `altered/zalgo` | `non-nfc@1`, `excessive-marks@1` |
| `altered/trailing-spaces` | `line-end-whitespace@1`, `outer-whitespace@1`, `repeated-spaces@1` |
| `altered/tag-payload` | `tag-payloads@1`, `invisibles@1` |
| `altered/noncharacter` | `unassigned@1` |
| `altered/unregistered-vs` | `invisibles@1` |
| `altered/latin-zwsp` | `invisibles@1`, `paste-debris@1` |
| `altered/bom-start` | `invisibles@1`, `paste-debris@1` |
| `altered/soft-hyphen` | `soft-hyphens@1` |
| `altered/private-use` | `private-use@1` |
| `altered/fullwidth` | `width-forms@1` (6) |
| `altered/replacement` | none |
| `altered/latin-zwnj` | `invisibles@1` |
| `altered/emoji-zwnj` | `emoji@1` (2), `invisibles@1` |
| `altered/persian-latin-i` | `mixed-script-words@1` |
| `altered/greek-o` | `mixed-script-words@1` |
| `altered/thai-cyrillic-a` | `mixed-script-words@1` |
| `altered/tatweel-cyrillic-a` | `mixed-script-words@1` |
| `altered/bold-letter` | `styled-alphanumerics@1` |
| `altered/tatweel-split` | `mixed-script-words@1` |
| `altered/thai-insertion` | `mixed-script-words@1` |
| `altered/lao-insertion` | `mixed-script-words@1` |
| `altered/khmer-insertion` | `mixed-script-words@1` |
| `altered/myanmar-insertion` | `mixed-script-words@1` |
<!-- END TABLE: fixtures -->

## What fields decide

Each sentence was checked as it stands under `prose@1` and `label@1` with any writing system allowed. A field passes a sentence unchanged, passes it after repairs or refuses it. A repaired sentence counts once under each repair it needed, and a refused one under each rule it violates at the check that refused it, so a sentence can count under more than one rule.

<!-- BEGIN TABLE: decisions -->
| Decision | `eng_Latn` | `fra_Latn` | `tha_Thai` | `pes_Arab` | `arb_Arab` | `jpn_Jpan` | `hin_Deva` | `yor_Latn` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Sentences | 997 | 997 | 997 | 997 | 997 | 997 | 997 | 997 |
| **`prose@1`** | | | | | | | | |
| Passed unchanged | 997 | 995 | 775 | 963 | 967 | 997 | 887 | 698 |
| Passed with repairs | · | 2 | 221 | 34 | 28 | · | 109 | 291 |
| Repaired by `non-nfc@1` | · | · | · | · | 9 | · | 89 | 291 |
| Repaired by `paste-debris@1` | · | · | 2 | 34 | · | · | 7 | · |
| Repaired by `line-end-whitespace@1` | · | 2 | 219 | · | 19 | · | 13 | · |
| Refused | · | · | 1 | · | 2 | · | 1 | 8 |
| Violates `detached-marks@1` | · | · | 1 | · | 2 | · | 1 | 8 |
| **`label@1`** | | | | | | | | |
| Passed unchanged | 996 | 847 | 774 | 959 | 967 | 997 | 878 | 696 |
| Passed with repairs | · | 146 | 221 | 37 | 28 | · | 111 | 293 |
| Repaired by `non-nfc@1` | · | · | · | · | 9 | · | 88 | 291 |
| Repaired by `paste-debris@1` | · | · | 2 | 34 | · | · | 7 | · |
| Repaired by `space-variants@1` | · | 146 | · | · | · | · | · | · |
| Repaired by `outer-whitespace@1` | · | 2 | 219 | 3 | 19 | · | 16 | 2 |
| Refused | 1 | 4 | 2 | 1 | 2 | · | 8 | 8 |
| Violates `repeated-spaces@1` | 1 | 4 | 1 | · | · | · | 7 | · |
| Violates `detached-marks@1` | · | · | 1 | · | 2 | · | 1 | 8 |
| Violates `mixed-script-words@1` | · | · | · | 1 | · | · | · | · |
<!-- END TABLE: decisions -->

The fields refuse ordinary edited text only for its own typing errors and the one lookalike: `prose@1` refuses 12 of the 7,976 sentences, each for an accent or vowel sign with no letter to attach to, and `label@1` also refuses the 13 with a double space and the Persian sentence with a Latin letter in a word.

With `latin-text@1` in place of any writing system, the English, French and Yoruba sentences give these decisions.

<!-- BEGIN TABLE: decisions-latin -->
| Decision | `eng_Latn` | `fra_Latn` | `yor_Latn` |
| --- | ---: | ---: | ---: |
| Sentences | 997 | 997 | 997 |
| **`prose@1`** | | | |
| Passed unchanged | 997 | 995 | 204 |
| Passed with repairs | · | 2 | 2 |
| Repaired by `non-nfc@1` | · | · | 2 |
| Repaired by `line-end-whitespace@1` | · | 2 | · |
| Refused | · | · | 791 |
| Violates `detached-marks@1` | · | · | 8 |
| Violates `repertoire@1` | · | · | 791 |
| **`label@1`** | | | |
| Passed unchanged | 996 | 847 | 203 |
| Passed with repairs | · | 146 | 3 |
| Repaired by `non-nfc@1` | · | · | 2 |
| Repaired by `space-variants@1` | · | 146 | · |
| Repaired by `outer-whitespace@1` | · | 2 | 1 |
| Refused | 1 | 4 | 791 |
| Violates `repeated-spaces@1` | 1 | 4 | · |
| Violates `detached-marks@1` | · | · | 8 |
| Violates `repertoire@1` | · | · | 791 |
<!-- END TABLE: decisions-latin -->

`latin-text@1` changes no decision for English or French: `prose@1` keeps the French no-break and thin spaces, which every pack admits, and `label@1` replaces them with ordinary spaces. It refuses 783 Yoruba sentences (79%) that pass with any writing system, so a field that may receive Yoruba should allow any writing system.

## What the extension shows

Each sentence was given to the browser extension's own check and presentation code, running its packaged WebAssembly engine under Node.js, as if it had been copied. The check is the `review@1` classification that `text-inspect` and the debugger use too, so this is also what they report for each sentence. The headline the popup and tooltip show either warns, with a red `!` on the toolbar button, names ordinary typography without a warning, names only the writing system, or says the check could not finish. [`createInspector` in inspect.mjs](../../../../browser-extension/src/inspect.mjs) · [`presentInspection` in present.mjs](../../../../browser-extension/src/present.mjs)

<!-- BEGIN TABLE: notifications -->
| Headline | `eng_Latn` | `fra_Latn` | `tha_Thai` | `pes_Arab` | `arb_Arab` | `jpn_Jpan` | `hin_Deva` | `yor_Latn` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Sentences | 997 | 997 | 997 | 997 | 997 | 997 | 997 | 997 |
| Warns | · | · | 3 | 1 | 2 | · | 8 | 8 |
| Names ordinary typography, no warning | · | 146 | · | 34 | 9 | · | 89 | 299 |
| Names only the writing system | 997 | 851 | 994 | 962 | 986 | 997 | 900 | 690 |
| Could not finish | · | · | · | · | · | · | · | · |
<!-- END TABLE: notifications -->

The extension warns for 22 of the 7,976 sentences, each for a defect in the source text described under the findings above, and names the French no-break and thin spaces, the Persian non-joiners beside a space and the decomposed Arabic, Hindi and Yoruba spellings without a warning.

These are all the warning headlines, with the quoted word in the mixed-script warning left out.

<!-- BEGIN TABLE: warnings -->
| Warning headline | Sentences |
| --- | --- |
| `Hidden spacing (2): U+200B ZERO WIDTH SPACE` | `hin_Deva` 7 |
| `Detached combining mark: U+0300 COMBINING GRAVE ACCENT` | `yor_Latn` 4 |
| `Detached combining mark: U+0301 COMBINING ACUTE ACCENT` | `yor_Latn` 2 |
| `Detached combining mark: U+064C ARABIC DAMMATAN` | `arb_Arab` 2 |
| `Hidden spacing: U+200B ZERO WIDTH SPACE` | `tha_Thai` 2 |
| `Detached combining mark (2): U+0301 COMBINING ACUTE ACCENT` | `yor_Latn` 1 |
| `Detached combining mark: U+0323 COMBINING DOT BELOW` | `yor_Latn` 1 |
| `Detached combining mark: U+0948 DEVANAGARI VOWEL SIGN AI` | `hin_Deva` 1 |
| `Detached combining mark: U+0E49 THAI CHARACTER MAI THO` | `tha_Thai` 1 |
| `Mixed-script word: … · Latin U+0069` | `pes_Arab` 1 |
<!-- END TABLE: warnings -->

Every warning names the character, or for a mixed-script word the odd letter's script, so a reader can judge it from the headline alone.

For the project fixtures, the table gives the decisions of both fields with any writing system and the extension's headline.

<!-- BEGIN TABLE: fixture-outcomes -->
| Fixture | `prose@1` | `label@1` | Extension headline |
| --- | --- | --- | --- |
| `maths/area-unit` | passes | refuses: `styled-alphanumerics@1` | names: `No warnings · Latin text · Compatibility character (2)` |
| `maths/mass-energy` | passes | refuses: `styled-alphanumerics@1` | names: `No warnings · Latin text · <00B2> SUPERSCRIPT TWO` |
| `maths/subscripts` | passes | refuses: `styled-alphanumerics@1` | names: `No warnings · Latin text · Compatibility character (2)` |
| `maths/water` | passes | refuses: `styled-alphanumerics@1` | names: `No warnings · Latin text · <2082> SUBSCRIPT TWO` |
| `maths/number-sets` | passes | refuses: `styled-alphanumerics@1` | names: `No warnings · Latin text · Compatibility character (2)` |
| `maths/fraction-degree` | passes | passes | names: `No warnings · Latin text · <00BD> VULGAR FRACTION ONE HALF` |
| `maths/bold-vector` | passes | refuses: `styled-alphanumerics@1` | names: `No warnings · Latin text · <1D42F> MATHEMATICAL BOLD SMALL V` |
| `maths/prime-minus` | passes | refuses: `styled-alphanumerics@1` | names: `No warnings · Latin text · <00B2> SUPERSCRIPT TWO` |
| `maths/inequality` | passes | passes | names: `No warnings · Latin text` |
| `maths/temperature` | passes | passes | names: `No warnings · Latin text` |
| `maths/exponent` | passes | refuses: `styled-alphanumerics@1` | names: `No warnings · Latin text · Compatibility character (2)` |
| `maths/ordinal` | passes | refuses: `styled-alphanumerics@1` | warns: `Styled lookalike (2)` |
| `maths/italic-variable` | passes | refuses: `styled-alphanumerics@1` | names: `No warnings · Latin text · <1D465> MATHEMATICAL ITALIC SMALL X` |
| `braille/two-words` | passes | passes | names: `No warnings · Braille text` |
| `braille/blank-only` | passes | refuses: `blank@1`, `blank-substitutes@1` | warns: `Blank substitute: U+2800 BRAILLE PATTERN BLANK` |
| `braille/inside-latin` | passes | refuses: `blank-substitutes@1` | warns: `Blank substitute: U+2800 BRAILLE PATTERN BLANK` |
| `joining/persian-zwnj` | passes | passes | names: `No warnings · Arabic text` |
| `joining/persian-plural` | passes | passes | names: `No warnings · Arabic text` |
| `joining/hindi-zwj` | passes | passes | names: `No warnings · Devanagari text` |
| `joining/hindi-zwnj` | passes | passes | names: `No warnings · Devanagari text` |
| `joining/emoji-zwj` | passes | passes | names: `No warnings · Digits, punctuation and symbols · Emoji` |
| `joining/flag-tags` | passes | passes | names: `No warnings · Digits, punctuation and symbols · Emoji` |
| `joining/thai-zwsp` | passes | passes | names: `No warnings · Thai text` |
| `joining/khmer-zwsp` | passes | passes | names: `No warnings · Khmer text` |
| `joining/variation-pair` | passes | passes | names: `No warnings · Latin text` |
| `joining/persian-plural-reh` | passes | passes | names: `No warnings · Arabic text` |
| `joining/persian-comma` | repairs `paste-debris@1` | repairs `paste-debris@1` | names: `No warnings · Arabic text · U+200C ZERO WIDTH NON-JOINER` |
| `joining/persian-tanwin` | repairs `paste-debris@1` | repairs `paste-debris@1` | names: `No warnings · Arabic text · U+200C ZERO WIDTH NON-JOINER` |
| `joining/persian-word-start` | repairs `paste-debris@1` | repairs `paste-debris@1` | names: `No warnings · Arabic text · U+200C ZERO WIDTH NON-JOINER` |
| `words/thai-latin` | passes | passes | names: `No warnings · Thai and Latin text` |
| `words/arabic-tatweel` | passes | passes | names: `No warnings · Latin and Arabic text` |
| `words/chinese-greek` | passes | passes | names: `No warnings · Han and Greek text` |
| `words/japanese-latin` | passes | passes | names: `No warnings · Katakana and Latin text` |
| `altered/cyrillic-a` | passes | refuses: `mixed-script-words@1` | warns: `Mixed-script word: p[<0430>]ypal · Cyrillic U+0430` |
| `altered/zwsp-command` | repairs `paste-debris@1` | repairs `paste-debris@1` | warns: `Hidden spacing: U+200B ZERO WIDTH SPACE` |
| `altered/rlo-filename` | refuses: `bidi-controls@1`, `invisibles@1` | refuses: `bidi-controls@1`, `invisibles@1` | warns: `Direction override: U+202E RIGHT-TO-LEFT OVERRIDE` |
| `altered/bell` | refuses: `controls-except-lf@1` | refuses: `controls-except-lf@1` | warns: `Control character: U+0007 BELL` |
| `altered/mixed-digits` | passes | passes | names: `No warnings · Latin and Arabic/Thaana/Yezidi text` |
| `altered/zalgo` | refuses: `excessive-marks@1` | refuses: `excessive-marks@1` | warns: `Excessive combining marks: U+0301 U+0302 U+0303 U+0304 U+0306 U+0307 U+0308 U+030A` |
| `altered/trailing-spaces` | repairs `line-end-whitespace@1` | repairs `outer-whitespace@1` | names: `No warnings · Latin text` |
| `altered/tag-payload` | refuses: `tag-payloads@1`, `invisibles@1` | refuses: `tag-payloads@1`, `invisibles@1` | warns: `Hidden tag characters: 3 spell hidden text` |
| `altered/noncharacter` | refuses: `unassigned@1` | refuses: `unassigned@1` | warns: `Unassigned character: U+FDD0 NONCHARACTER` |
| `altered/unregistered-vs` | refuses: `invisibles@1` | refuses: `invisibles@1` | warns: `Unexplained variation selectors: U+FE0F VARIATION SELECTOR-16` |
| `altered/latin-zwsp` | repairs `paste-debris@1` | repairs `paste-debris@1` | warns: `Hidden spacing: U+200B ZERO WIDTH SPACE` |
| `altered/bom-start` | repairs `paste-debris@1` | repairs `paste-debris@1` | warns: `Invisible character: U+FEFF ZERO WIDTH NO-BREAK SPACE` |
| `altered/soft-hyphen` | passes | repairs `soft-hyphens@1` | names: `No warnings · Latin text · U+00AD SOFT HYPHEN` |
| `altered/private-use` | refuses: `private-use@1` | refuses: `private-use@1` | names: `No warnings · Latin text · U+E000 PRIVATE USE` |
| `altered/fullwidth` | passes | passes | names: `No warnings · Latin text` |
| `altered/replacement` | passes | passes | names: `No warnings · Latin text` |
| `altered/latin-zwnj` | refuses: `invisibles@1` | refuses: `invisibles@1` | warns: `Unjustified joiner: U+200C ZERO WIDTH NON-JOINER` |
| `altered/emoji-zwnj` | refuses: `invisibles@1` | refuses: `invisibles@1` | warns: `Unjustified joiner: U+200C ZERO WIDTH NON-JOINER` |
| `altered/persian-latin-i` | passes | refuses: `mixed-script-words@1` | warns: `Mixed-script word: <0645><0631><062F>[i] · Latin U+0069` |
| `altered/greek-o` | passes | refuses: `mixed-script-words@1` | warns: `Mixed-script word: g[<03BF>][<03BF>]gle` |
| `altered/thai-cyrillic-a` | passes | refuses: `mixed-script-words@1` | warns: `Mixed-script word: p[<0430>]ypal · Cyrillic U+0430` |
| `altered/tatweel-cyrillic-a` | passes | refuses: `mixed-script-words@1` | warns: `Mixed-script word: p[<0430>]ypal · Cyrillic U+0430` |
| `altered/bold-letter` | passes | refuses: `styled-alphanumerics@1` | warns: `Styled lookalike: U+1D41A MATHEMATICAL BOLD SMALL A` |
| `altered/tatweel-split` | passes | refuses: `mixed-script-words@1` | warns: `Mixed-script word: p[<0640>][<0430>][<0640>]ypal` |
| `altered/thai-insertion` | passes | refuses: `mixed-script-words@1` | warns: `Mixed-script word: ba[<0E17>]k · Thai U+0E17` |
| `altered/lao-insertion` | passes | refuses: `mixed-script-words@1` | warns: `Mixed-script word: yo[<0E9A>]tube · Lao U+0E9A` |
| `altered/khmer-insertion` | passes | refuses: `mixed-script-words@1` | warns: `Mixed-script word: face[<1794>]ook · Khmer U+1794` |
| `altered/myanmar-insertion` | passes | refuses: `mixed-script-words@1` | warns: `Mixed-script word: g[<101D>]ogle · Myanmar U+101D` |
<!-- END TABLE: fixture-outcomes -->

Of the 28 altered fixtures, `label@1` refuses 20: the 10 that hide a letter of another script in a word, the mathematical bold a in `altered/bold-letter` and 9 others, which `prose@1` refuses too. Both delete the hidden character from 3 with the paste-debris repair, trim the trailing spaces from 1 and pass the 3 whose effect no rule matches. `prose@1` keeps the soft hyphen in `altered/soft-hyphen`, and `label@1` deletes it. `prose@1` passes the 10 mathematical fixtures with styled letters or digits, and `label@1` refuses them. The extension warns for 22 altered fixtures, including `altered/bold-letter` and `altered/zalgo`, whose stack of eight marks it names as excessive marks although `non-nfc@1` also matches it, and for the ordinal 1ˢᵗ, whose two styled letters touch. It names `altered/private-use` and `altered/soft-hyphen` without a warning, as it does every private-use character and soft hyphen.

## Sources and reproduction

The FLORES-200 archive is identified by its SHA-256, `b8b0b76783024b85797e5cc75064eb83fc5288b41e9654dabc7be6ae944011f6` (25,585,843 bytes). Its locations, the eight member files and their digests are listed in [sources.toml](../../../tools/corpus/sources.toml). The data is licensed under CC BY-SA 4.0, as the [repository README](https://github.com/facebookresearch/flores/blob/a6c830c6e1051fb4ac1a44b32358f00463f332bd/README.md#licenses) states. The archive itself carries no licence file. It is the work of the NLLB Team, Marta R. Costa-jussà, James Cross and others, "No Language Left Behind: Scaling Human-Centered Machine Translation" (2022), building on Goyal et al. (2021) and Guzmán et al. (2019). This page publishes counts and sample identifiers only, never sentence text.

The measurements read a prepared stream of 7,976 sentences with SHA-256 `e6b9efbf076b72998de161ea3b01586601cc51510b9e8ae2cc070621318ad883` and the fixture stream `21216e3c2f62755c831ce52c254ae6ed2d7dc973d3f3a73706a07057a8f599ec`, under edition `u18.0.0-e18.0-cldr49-r1`. The summary records both digests and the feature vocabulary's digest. [Summary](incidence.summary.json) · [Vocabulary](features.manifest.json)

Run these commands from the root of a checkout of the repository, which holds the tools the packaged documentation lacks. Only the first needs a network connection; it stores the archive under `target/corpus/sha256/` by its digest, and a copy placed there under that name works as well. The field decisions and the extension's headlines come from `outcomes.mjs`, which loads the extension package that `build-extension.py` writes.

```sh
uv run --no-project python -I text-policy/tools/corpus/fetch.py
uv run --offline --no-project python -I text-policy/tools/corpus/prepare.py
cargo build --release --locked -p text-policy --bin text-inspect
T=target/release/text-inspect R=target/corpus/results E=text-policy/docs/evidence/corpus
mkdir -p "$R"
"$T" facts --samples target/corpus/flores200/prepared/multilingual-1.jsonl --by variety \
  --results "$R/flores.results.jsonl" > "$R/flores.summary.json"
"$T" facts --samples text-policy/tools/corpus/fixtures/attention-1.jsonl --by variety \
  --results "$R/fixtures.results.jsonl" > "$R/fixtures.summary.json"
"$T" facts --merge "$R/flores.summary.json" "$R/fixtures.summary.json" > "$E/incidence.summary.json"
"$T" facts --manifest > "$E/features.manifest.json"
uv run --offline --no-project python -I scripts/build-extension.py
node text-policy/tools/corpus/outcomes.mjs --out "$R/outcomes.jsonl" \
  target/corpus/flores200/prepared/multilingual-1.jsonl text-policy/tools/corpus/fixtures/attention-1.jsonl
uv run --offline --no-project python -I text-policy/tools/corpus/report.py \
  --summary "$E/incidence.summary.json" --fixture-results "$R/fixtures.results.jsonl" \
  --outcomes "$R/outcomes.jsonl"
```

To read the contexts behind a cell, from the same checkout, give the feature and language to the review script, which escapes every non-ASCII character as `<XXXX>`:

```sh
uv run --offline --no-project python -I text-policy/tools/corpus/review.py \
  --results target/corpus/results/flores.results.jsonl \
  --samples target/corpus/flores200/prepared/multilingual-1.jsonl \
  --feature rule/paste-debris@1 --stratum pes_Arab
```
