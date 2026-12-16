# Rule incidence in multilingual text

In 7,976 edited sentences in eight languages, most rules match nothing or match real defects. 3% of Persian sentences contain a zero-width non-joiner beside a space or punctuation. `invisibles@1` and `paste-debris@1` both match it as paste debris, and the paste-debris repair deletes it, so `prose@1` with an unrestricted repertoire accepts 996 of 997 Persian sentences and refuses the one that puts a Latin letter in a Persian word. Keep `non-nfc@1` a repair, since 30% of Yoruba and 9% of Hindi sentences are not in NFC.

## What was counted

Each sentence of the [FLORES-200](https://github.com/facebookresearch/flores/blob/a6c830c6e1051fb4ac1a44b32358f00463f332bd/flores200/README.md) dev split is one sample, 997 per language. Inspection counts every completed match of every rule's matcher against the original sentence, with no repairs and no policy. A count therefore says what the text contains, not what a field would refuse, and overlapping rules each count their own matches. The `exempt/` rows count format characters that `invisibles@1` passes because of their context, such as a zero-width non-joiner between Persian letters. A non-joiner beside a space or punctuation counts under `rule/invisibles@1` and `rule/paste-debris@1` instead, as other paste debris does. Each `repertoire/` row counts what the repertoire matcher reports with exactly that one pack selected. [Inspection facts](../../inspector.md#count-what-texts-contain)

The tables give sentences with at least one match per thousand sentences, then matches per million scalars. A scalar is one Unicode code point other than a surrogate. The complete aggregate, with exact counts and both rates for every feature and language, is in [incidence.tsv](incidence.tsv).

FLORES sentences are professional translations of the same 997 English sentences, so they show ordinary edited writing and say little about text damaged by copying and pasting. The corpus has no labels: whether each match deserved a warning comes from reading every flagged context, as described under each finding.

## Findings

**Persian zero-width non-joiners.** The Persian sentences contain 1,712 U+200C ZERO WIDTH NON-JOINER. `invisibles@1` passes the 1,675 in 713 sentences that sit between two Persian letters. 9 of those follow a letter that never joins to the left, mostly REH (U+0631), before the plural suffix spelled U+0647 U+0627, which is standard Persian spelling. The other 37, in 34 sentences (3%), sit beside a space or punctuation, where they cannot affect display: 33 directly before a space, mostly after the Arabic comma (U+060C) or after the tanwin mark U+064B, and 4 at the start of a word. `invisibles@1` and `paste-debris@1` both match these 37, and the paste-debris repair deletes them. A policy that refuses `invisibles@1` without that repair refuses the 34 sentences. They also produce all 21 of Persian's `detached-marks@1` matches, because after punctuation or a space they have no base to attach to. Under `prose@1` with an unrestricted repertoire, the repair removes them, and with them every `invisibles@1` and `detached-marks@1` match, before the guard checks the text.

**Mixed-script words.** `mixed-script-words@1` matches one Persian sentence, in which a Latin "i" replaces the final YEH (U+06CC) of a word: a real substitution of the kind the rule exists for. It matches nothing in Thai, where the Latin abbreviation "wfh" sits inside a clause written without spaces, or in Arabic, where a Latin name follows the prefix LAM (U+0644) and TATWEEL (U+0640), which is ordinary Arabic typography. A word ends at tatweel after a cursive letter such as LAM, and where a script written without spaces between words meets another script, unless those letters sit inside a word of one other script.

**Normalization.** `non-nfc@1` matched 297 Yoruba sentences (30%), with 1,985 segments that spell a tone mark or the dot below as a separate combining character, such as n followed by U+0300 COMBINING GRAVE ACCENT. It matched 90 Hindi sentences (9%). Of their 131 segments, 129 use a precomposed nukta letter such as U+095E DEVANAGARI LETTER FA, which NFC decomposes, and 2 type the nukta after the virama. In Arabic it matched 10 sentences that type SHADDA (U+0651) before FATHA or KASRA, the reverse of canonical order. These are ordinary spellings, and both field profiles repair this rule rather than refuse it.

**Writing-system packs.** `latin@1` refuses 791 Yoruba sentences (79%), whose letters with a dot below and a tone mark are outside its spellings. It refuses 146 French sentences (15%) because of U+00A0 NO-BREAK SPACE and U+2009 THIN SPACE, which French typography puts inside guillemets, before colons, semicolons and units, and between digit groups. `space-variants@1` matches the same 263 spaces. `cjk-limited@1` refuses 124 Japanese sentences (12%), almost all for Latin letters such as HIV, which a field allowing both packs would accept.

**Stray marks and spaces.** `detached-marks@1` found combining marks after a space or at the start of a sentence: 8 Yoruba sentences, 2 Arabic tanwin marks, 1 Hindi vowel sign and 1 Thai tone mark. These are typing errors in the source text, so the warnings are correct. 219 Thai sentences (22%) end in a space, as do 19 Arabic and 13 Hindi sentences. `repeated-spaces@1` found double spaces in English (1), French (4), Hindi (7) and Thai (1).

**Zero-width spaces.** Thai puts no character between words, and these sentences contain only 4 U+200B ZERO WIDTH SPACE. 2 sit between Thai words and pass. The other 2 come at the end of a sentence or before a space, and `invisibles@1` and `paste-debris@1` flag both. Hindi has 14 in 7 sentences, always as a pair after a space: debris, correctly flagged. This corpus cannot test the Thai word-break exception.

**No matches.** No sentence matched controls, bidirectional controls, tag characters, emoji, private-use or unassigned scalars, styled alphanumerics, line breaks, hyphen variants, nonstandard separators, excessive marks or blank text. That is expected for edited translations. Real pasted text needs a different corpus.

## Incidence by language

Sentences with at least one match, per thousand sentences. A dot means none.

<!-- BEGIN TABLE: incidence -->
| Feature | `eng_Latn` | `fra_Latn` | `tha_Thai` | `pes_Arab` | `arb_Arab` | `jpn_Jpan` | `hin_Deva` | `yor_Latn` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Sentences | 997 | 997 | 997 | 997 | 997 | 997 | 997 | 997 |
| `rule/tag-payloads@1` | · | · | · | · | · | · | · | · |
| `rule/emoji@1` | · | · | · | · | · | · | · | · |
| `rule/bidi-controls@1` | · | · | · | · | · | · | · | · |
| `rule/invisibles@1` | · | · | 2 | 34 | · | · | 7 | · |
| `rule/controls@1` | · | · | · | · | · | · | · | · |
| `rule/controls-except-tab-lf@1` | · | · | · | · | · | · | · | · |
| `rule/controls-except-lf@1` | · | · | · | · | · | · | · | · |
| `rule/styled-alphanumerics@1` | · | · | · | · | · | · | · | · |
| `rule/private-use@1` | · | · | · | · | · | · | · | · |
| `rule/unassigned@1` | · | · | · | · | · | · | · | · |
| `rule/non-nfc@1` | · | · | · | · | 10 | · | 90 | 298 |
| `rule/cr@1` | · | · | · | · | · | · | · | · |
| `rule/line-breaks@1` | · | · | · | · | · | · | · | · |
| `rule/paste-debris@1` | · | · | 2 | 34 | · | · | 7 | · |
| `rule/space-variants@1` | · | 146 | · | · | · | · | · | · |
| `rule/hyphen-variants@1` | · | · | · | · | · | · | · | · |
| `rule/nonstandard-separators@1` | · | · | · | · | · | · | · | · |
| `rule/line-end-whitespace@1` | · | 2 | 220 | · | 19 | · | 13 | · |
| `rule/outer-whitespace@1` | · | 2 | 220 | 3 | 19 | · | 16 | 2 |
| `rule/repeated-spaces@1` | 1 | 4 | 1 | · | · | · | 7 | · |
| `rule/detached-marks@1` | · | · | 1 | 21 | 2 | · | 1 | 8 |
| `rule/excessive-marks@1` | · | · | · | · | · | · | · | · |
| `rule/blank@1` | · | · | · | · | · | · | · | · |
| `rule/mixed-script-words@1` | · | · | · | 1 | · | · | · | · |
| `repertoire/cjk-limited@1` | 1000 | 1000 | 1000 | 1000 | 1000 | 124 | 1000 | 1000 |
| `repertoire/cyrillic-limited@1` | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 |
| `repertoire/greek-limited@1` | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 | 1000 |
| `repertoire/latin@1` | · | 146 | 1000 | 1000 | 1000 | 1000 | 1000 | 793 |
| `exempt/invisibles@1/virama-joiner` | · | · | · | · | · | · | 1 | · |
| `exempt/invisibles@1/joining-zwnj` | · | · | · | 715 | · | · | · | · |
| `exempt/invisibles@1/word-break-zwsp` | · | · | 1 | · | · | · | · | · |
| `exempt/invisibles@1/registered-variation` | · | · | · | · | · | · | · | · |
| `exempt/invisibles@1/emoji-sequence` | · | · | · | · | · | · | · | · |
<!-- END TABLE: incidence -->

Matches per million scalars, for features with at least one match.

<!-- BEGIN TABLE: prevalence -->
| Feature | `eng_Latn` | `fra_Latn` | `tha_Thai` | `pes_Arab` | `arb_Arab` | `jpn_Jpan` | `hin_Deva` | `yor_Latn` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Scalars | 125194 | 148791 | 120487 | 119020 | 110593 | 54658 | 125383 | 122374 |
| `rule/invisibles@1` | · | · | 17 | 311 | · | · | 112 | · |
| `rule/non-nfc@1` | · | · | · | · | 99 | · | 1045 | 16221 |
| `rule/paste-debris@1` | · | · | 17 | 311 | · | · | 112 | · |
| `rule/space-variants@1` | · | 1768 | · | · | · | · | · | · |
| `rule/line-end-whitespace@1` | · | 13 | 1818 | · | 172 | · | 104 | · |
| `rule/outer-whitespace@1` | · | 13 | 1818 | 25 | 172 | · | 136 | 16 |
| `rule/repeated-spaces@1` | 8 | 27 | 8 | · | · | · | 72 | · |
| `rule/detached-marks@1` | · | · | 8 | 176 | 18 | · | 8 | 74 |
| `rule/mixed-script-words@1` | · | · | · | 8 | · | · | · | · |
| `repertoire/cjk-limited@1` | 809687 | 811494 | 923901 | 797975 | 816236 | 12386 | 757487 | 782879 |
| `repertoire/cyrillic-limited@1` | 809687 | 811494 | 923901 | 797975 | 816236 | 976124 | 757487 | 782879 |
| `repertoire/greek-limited@1` | 809687 | 811494 | 923901 | 797975 | 816236 | 976124 | 757487 | 782879 |
| `repertoire/latin@1` | · | 1768 | 903085 | 786322 | 813668 | 964086 | 755581 | 33675 |
| `exempt/invisibles@1/virama-joiner` | · | · | · | · | · | · | 8 | · |
| `exempt/invisibles@1/joining-zwnj` | · | · | · | 14073 | · | · | · | · |
| `exempt/invisibles@1/word-break-zwsp` | · | · | 17 | · | · | · | · | · |
<!-- END TABLE: prevalence -->

## Project fixtures

Sixty-one short texts written for this project test what rules do with mathematical typography, Braille, joining controls, words that change script and deliberately altered text. Each altered fixture adds one effect to ordinary text, such as a Cyrillic letter in a Latin word or a right-to-left override in a file name. The table gives each fixture's rule matches and exemptions, with counts above one in parentheses. [Fixture texts](../../../tools/corpus/fixtures/attention-1.jsonl)

`styled-alphanumerics@1` matches 10 of the 13 mathematical fixtures. The browser extension names a superscript or subscript digit, or a styled letter with no letter beside it, such as U+211D DOUBLE-STRUCK CAPITAL R or a mathematical italic x, without a warning. Of the maths fixtures it warns only for the ordinal 1ˢᵗ (U+02E2 U+1D57), whose two styled letters touch, and it warns for the mathematical bold a inside `altered/bold-letter`. The four `words/` fixtures match no rule, while the altered fixtures that hide a Cyrillic, Greek, Latin, Thai, Lao, Khmer or Myanmar letter in a word still match `mixed-script-words@1`, including inside Thai text, after tatweel and with tatweel on both sides of the inserted letter. The extension names the non-joiners in `joining/persian-comma`, `joining/persian-tanwin` and `joining/persian-word-start` without a warning, since beside a space or punctuation in Arabic-script text they change nothing visible, and warns for the one between Latin letters in `altered/latin-zwnj`. Four fixtures carry an effect that no rule matches. Three altered ones mix Latin and Arabic-Indic digits in a number, spell a word in fullwidth letters and contain U+FFFD REPLACEMENT CHARACTER, and `braille/inside-latin` puts a Braille blank (U+2800) inside a Latin label. Each corresponds to a deferred mechanism in the [coverage audit](../../../coverage/u18.0.0-e18.0-cldr49-r1/audit.md#deferred).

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
| `braille/blank-only` | `blank@1` |
| `braille/inside-latin` | none |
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
| `joining/persian-comma` | `invisibles@1`, `paste-debris@1`, `detached-marks@1` |
| `joining/persian-tanwin` | `invisibles@1`, `paste-debris@1` |
| `joining/persian-word-start` | `invisibles@1`, `paste-debris@1`, `detached-marks@1` |
| `words/thai-latin` | none |
| `words/arabic-tatweel` | none |
| `words/chinese-greek` | none |
| `words/japanese-latin` | none |
| `altered/cyrillic-a` | `mixed-script-words@1` |
| `altered/zwsp-command` | `invisibles@1`, `paste-debris@1` |
| `altered/rlo-filename` | `bidi-controls@1`, `invisibles@1` |
| `altered/bell` | `controls@1`, `controls-except-tab-lf@1`, `controls-except-lf@1` |
| `altered/mixed-digits` | none |
| `altered/zalgo` | `non-nfc@1`, `excessive-marks@1` |
| `altered/trailing-spaces` | `line-end-whitespace@1`, `outer-whitespace@1`, `repeated-spaces@1` |
| `altered/tag-payload` | `tag-payloads@1`, `invisibles@1`, `detached-marks@1` |
| `altered/noncharacter` | `unassigned@1` |
| `altered/unregistered-vs` | `invisibles@1` |
| `altered/latin-zwsp` | `invisibles@1`, `paste-debris@1` |
| `altered/bom-start` | `invisibles@1`, `paste-debris@1` |
| `altered/soft-hyphen` | `invisibles@1`, `paste-debris@1` |
| `altered/private-use` | `private-use@1` |
| `altered/fullwidth` | none |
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

## Sources and reproduction

The FLORES-200 archive is identified by its SHA-256, `b8b0b76783024b85797e5cc75064eb83fc5288b41e9654dabc7be6ae944011f6` (25,585,843 bytes). Its locations, the eight member files and their digests are listed in [sources.toml](../../../tools/corpus/sources.toml). The data is licensed under CC BY-SA 4.0, as the [repository README](https://github.com/facebookresearch/flores/blob/a6c830c6e1051fb4ac1a44b32358f00463f332bd/README.md#licenses) states. The archive itself carries no licence file. It is the work of the NLLB Team, Marta R. Costa-jussà, James Cross and others, "No Language Left Behind: Scaling Human-Centered Machine Translation" (2022), building on Goyal et al. (2021) and Guzmán et al. (2019). This page publishes counts and sample identifiers only, never sentence text.

The measurement read a prepared stream of 7,976 sentences with SHA-256 `e6b9efbf076b72998de161ea3b01586601cc51510b9e8ae2cc070621318ad883` and the fixture stream `21216e3c2f62755c831ce52c254ae6ed2d7dc973d3f3a73706a07057a8f599ec`, under edition `u18.0.0-e18.0-cldr49-r1`. The summary records both digests and the feature vocabulary's digest. [Summary](incidence.summary.json) · [Vocabulary](features.manifest.json)

Run these commands from the repository root. Only the first needs a network connection; it stores the archive under `target/corpus/sha256/` by its digest, and a copy placed there under that name works as well.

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
uv run --offline --no-project python -I text-policy/tools/corpus/report.py \
  --summary "$E/incidence.summary.json" --fixture-results "$R/fixtures.results.jsonl"
```

To read the contexts behind a cell, give the feature and language to the review script, which escapes every non-ASCII character as `<XXXX>`:

```sh
uv run --offline --no-project python -I text-policy/tools/corpus/review.py \
  --results target/corpus/results/flores.results.jsonl \
  --samples target/corpus/flores200/prepared/multilingual-1.jsonl \
  --feature rule/paste-debris@1 --stratum pes_Arab
```

To see what a field does with each sentence of one language, evaluate them under the field profile. This counts the sentences that pass and, for each refusal, the rule that decides it:

```sh
uv run --offline --no-project python -I - pes_Arab <<'PY'
import collections, json, subprocess, sys
tally = collections.Counter()
for line in open("target/corpus/flores200/prepared/multilingual-1.jsonl", encoding="utf-8"):
    sample = json.loads(line)
    if sample["variety"] == sys.argv[1]:
        report = json.loads(subprocess.run(
            ["target/release/text-inspect", "--field", "prose@1", "--unrestricted", "--json"],
            input=sample["text"].encode(), capture_output=True).stdout)
        refusal = report.get("deciding_refusal") or {}
        tally[refusal.get("target", {}).get("id", report["outcome"])] += 1
print(dict(tally))
PY
```
