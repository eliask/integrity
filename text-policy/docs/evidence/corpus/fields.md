# What field policies do to real values

On 93,348 real values of twelve kinds of field, the field policies refuse almost nothing a person wrote except in three places: `prose` refuses every tab, which costs 27% of Enron email bodies and 8% of commit messages; `label` refuses two spaces in a row, which costs 3% of email subjects; and `prose` refuses the ideographic space that Japanese input methods type beside Latin words, which costs 3% of Japanese Stack Overflow posts. Change those three defaults before relying on the presets for these fields. Every other class of legitimate text they refuse is rare, at most 0.5 per thousand samples of a field; the remaining refusals are real problems or damage in the source.

## Findings

**Tabs in prose.** `prose` refuses every U+0009 CHARACTER TABULATION (`controls-except-lf`). It refused 1,342 of 5,000 Enron email bodies (27%) for tabs alone: forwarded headers, quoted text and tables. It refused 786 of 9,469 commit messages for tabs, 764 of them from GCC, whose ChangeLog entries are tab-indented by convention. The tab is legitimate layout in both fields. Fix: give message and body fields `controls-except-tab-lf` instead, which still refuses the other C0 controls; `source` already permits the tab.

**Repeated spaces in one-line fields.** `label` refuses two or more spaces in a row (`repeated-spaces`). That refused 153 of 5,000 email subjects (31 per thousand), mostly from report generators and typing slips, and 33 of 9,469 commit subjects, 8 of 21,000 person names and 2 of 6,000 post titles. None hides anything. Fix: repair the run to one space in `label`, as it already repairs outer whitespace, rather than refuse the value.

**The ideographic space beside Latin words.** Japanese input methods type U+3000 IDEOGRAPHIC SPACE for the space bar in Japanese input mode, so Japanese writers put it between Latin words, before code names and at the start of an indented line. `nonstandard-separators` refuses it under `prose` when no East Asian letter touches it, and `space-variants` replaces it with an ordinary space under `label`. It refused 93 of 3,000 Japanese Stack Overflow posts (31 per thousand) and 12 of 3,000 comments for U+3000 in sentences, and flattened it in 7 of 3,000 titles, as in "Python", U+3000, "venv". A further 52 posts and comments had it inside code, where it breaks a command a reader copies: a real problem. Fix: judge U+3000 by whether its line or field contains East Asian text, not by its immediate neighbours.

**Lookalike letters that are orthography.** `mixed-script-words` refused 6 of 60 sampled Ossetian person names, which write the Cyrillic letter U+04D5 with the identical Latin U+00E6 LATIN SMALL LETTER AE, as in a name ending in it, and 1 Chechen name that writes the palochka (U+04C0) as Latin capital I. The other 5 mixed-script names are real substitutions, such as Cyrillic a and o in a Latin name. Fix: let the rule accept those two substitutions inside Cyrillic words, or fold them to the Cyrillic letters before comparing.

**Smaller classes of legitimate text.**
- `styled-alphanumerics` refused 3 post titles: circled digits numbering steps in Japanese, and a double-struck Z in a German title asking about it. The review warns for the same circled digits in 11 Japanese posts. Titles are not identities: give title fields `label` without its spoofing rules.
- `detached-marks` refused a combining mark shown on U+00A0 NO-BREAK SPACE in a Unicode tools commit, which is how the Unicode Standard says to show a mark alone, and an umlaut written after a hyphen in the dictionary notation of a German plural. Fix: accept a mark on U+00A0 or U+25CC DOTTED CIRCLE.
- `latin-text` refused a romanized Kazakh name with U+02B9 MODIFIER LETTER PRIME for the soft sign, as ISO 9 writes it. Fix: add U+02B9 and U+02BA to the pack.
- The 64-grapheme limit refused 1 of 21,000 names, a Dutch name with six given names and a particle. Fix: a person-name limit of 128 graphemes.
- `mixed-script-words` refused a commit subject citing a file name that joins an Ethiopic and a Latin word with an underscore, and `label` refused one commit subject for a tab between a product and its version.
- `non-nfc` replaced U+0387 GREEK ANO TELEIA with U+00B7 in a commit message about U+0387: canonically equivalent, but no longer the character it names.

**Real problems.** In 8,000 user turns sent to a chatbot, `source` refused 11, each for something pasted: 4 controls from PDFs where a hyphen was, as in "bio", U+0002, "logical"; 3 with zero-width spaces or a byte-order mark; 3 with U+2028 LINE SEPARATOR used as a line break; and 1 soft hyphen. Each would be fixed by deleting the character or replacing it with LF, so a repair suffices where the recipe refuses. Person names held 12 real problems in 21,000: direction marks at the edge of a label, lookalike letters, a doubled joiner, a stray Sinhala sign and a private-use character standing for an unencoded Han character.

**Repairs.** `cr` repaired 5,251 of 6,000 Stack Exchange post bodies (875 per thousand), because browsers submit form text with CRLF; that is what the repair is for. The other repairs remove trailing spaces, compose decomposed letters, and delete zero-width spaces copied from documentation and soft hyphens copied from a dictionary page.

**No refusals.** No file name of 12,215 from 35 repositories and no formatted postal address of 478 from 251 countries was refused or repaired. `label` checks a file name's text only: a path grammar must still refuse `/` and NUL, `.` and `..`, a leading `-` where a name meets a command line, Windows device names and trailing dots and spaces, and must refuse rather than repair `non-nfc`, since renaming a file breaks what refers to it. In the sample, 64 names start with a dot and 49 contain a space.

**Source damage.** 148 email bodies and 4 subjects hold C0 controls that CMU's copy of the Enron corpus put where a non-ASCII character was: U+0001 before a comma where an apostrophe belongs, U+000F for n with tilde, U+0007 for bullets. 26 subject refusals come from header folding or an earlier mail system's wrapping, which left a tab or a second space. 15 Japanese Stack Overflow texts hold U+200C U+200B pairs in the middle of long words and identifiers, always as a pair and often inside a word no writer would split, so they were added after typing.

## What the extension shows

The review warned for 6 or fewer samples per thousand in every field except Enron email bodies, where the converted controls give 30 per thousand, and Stack Exchange posts, where the ideographic spaces give 28. Of its 21 mixed-script warnings on chatbot turns, 7 are real lookalike letters, such as a Latin c in a Russian surname; 10 are words of two scripts run together, from a missing space, a space lost in PDF extraction or a Russian suffix on a Latin acronym; and 4 are maths variables side by side, such as V followed by omega. Its styled-letter warnings in posts are circled digits numbering steps in Japanese and a superscript h in a reconstructed Proto-Indo-European form.

Samples warned per thousand, and the warnings found in most samples.

<!-- BEGIN TABLE: review -->
| Field | Most frequent warnings | Samples | Warned |
| --- | --- | ---: | ---: |
| comment | `separator` 15, `zero-width-space` 13, `joiner` 12 | 6000 | 6.0 |
| commit-message | `mixed-script-word` 4, `detached-mark` 1, `styled-letter` 1 | 9469 | 0.7 |
| commit-subject | `mixed-script-word` 2, `detached-mark` 1 | 9469 | 0.3 |
| email-body | `control` 149 | 5000 | 30 |
| email-display-name | none | 4717 | · |
| email-subject | `control` 4 | 5000 | 0.8 |
| filename | none | 12215 | · |
| llm-user-turn | `mixed-script-word` 21, `detached-mark` 6, `control` 4 | 8000 | 5.1 |
| person-name | `mixed-script-word` 12, `zero-width-space` 3, `detached-mark` 1 | 21000 | 0.8 |
| post-body | `separator` 145, `styled-letter` 12, `zero-width-space` 6 | 6000 | 28 |
| post-title | `separator` 7, `zero-width-space` 1 | 6000 | 1.3 |
| postal-address | none | 478 | · |
<!-- END TABLE: review -->

## What was counted

Each sample is one value as a field would receive it: a person name, an email display name, subject or body, a Stack Exchange comment, post body or title, a commit subject or whole message, a file name, a postal address or a user's turn to a chatbot. Each was checked as it stands under its field's policy with the text-inspect built from this repository, which passes it unchanged, passes it after repairs or refuses it; and under the review, which is what the browser extension shows. A repaired sample counts once under each repair it needed and a refused one under each rule it violated, so a sample can count under more than one rule. The pinned policy strings are in [fields.summary.json](fields.summary.json).

Every refused sample and every repair class was read and given one disposition: a real problem, legitimate text refused or wrongly repaired, or damage in the source. A refused sample counts once, under the first disposition that matches it in [dispositions.toml](../../../tools/fields/dispositions.toml), which lists real problems and source damage first, so a sample counts as falsely refused only when nothing else in it is refused. Whether a U+3000 sits in code is read from the Markdown approximately: in a fenced block, an indented line or between backticks.

Samples are drawn per source by the lowest SHA-256 of a fixed seed and each record's key, so the same archive gives the same sample in any order:

- **Person names:** labels of type PER in [ParaNames](https://github.com/bltlab/paranames/tree/32c6292207e3d231fb47404c270e43387d5e7cd2) 2024.05.07, from Wikidata: 60 per language for the 350 languages with at least 1,000, 21,000 in all. The Latin-script subset is the 270 languages in which at least 90% of the sampled labels spell every letter with a Latin letter. ParaNames drops labels whose script does not match the language, so it under-represents mixed-script names.
- **Email:** 5,000 messages of the [CMU Enron corpus](https://www.cs.cmu.edu/~enron/), one per Message-ID: the display name before the address in X-From (4,717 have one), the subject unfolded as RFC 5322 says, and the body. All are ASCII apart from the converted controls.
- **Comments and posts:** 3,000 each of comments, first post bodies in Markdown and first titles from the 2024-04 [Stack Exchange data dump](https://archive.org/details/stackexchange) of ja.stackoverflow.com and german.stackexchange.com.
- **Commits and file names:** the [repo corpus](../repos/repositories.md): up to 800 non-merge commits between the two pinned releases of each of the 11 flagship repositories and up to 200 recent commits of each of the 24 Unicode-spanning ones, 9,469 in all; and up to 400 distinct file names from each pinned tree.
- **Postal addresses:** the expected output of every per-country test case of [address-formatting](https://github.com/OpenCageData/address-formatting/tree/508583f99b5d230a89ef9ef2502f2cf3591e2183/testcases/countries): OpenStreetMap addresses formatted by a template as each country writes them, not typed by a person.
- **Chatbot turns:** 8,000 user turns from the first of 14 shards of [WildChat-1M](https://huggingface.co/datasets/allenai/WildChat-1M), 3,440 in English, 2,512 in Chinese, 665 in Russian and the rest in other languages.

The sources and their licences are in [sources.toml](../../../tools/fields/sources.toml): CC0 for Wikidata labels, CC BY-SA 4.0 for Stack Exchange, MIT for address-formatting, ODC-BY for WildChat, each repository's own for the repo corpus, and none stated for the Enron corpus, a public record. Enron and WildChat hold personal data, so only counts are published here.

These samples cannot show what private production data holds, whether a value was typed or pasted, or how it renders. No open corpus was found of postal addresses as people type them or of the display names people choose on a platform.

## Outcomes per field

Samples per thousand. A dot means none.

<!-- BEGIN TABLE: outcomes -->
| Field | Policy | Samples | Unchanged | Repaired | Refused |
| --- | --- | ---: | ---: | ---: | ---: |
| comment | `prose:any:line-end-whitespace=permit` | 6000 | 995 | 0.5 | 4.5 |
| commit-message | `prose:any` | 9469 | 912 | 5.2 | 83 |
| commit-subject | `label:any` | 9469 | 995 | 0.7 | 3.8 |
| email-body | `prose:any:line-end-whitespace=permit` | 5000 | 700 | 1.8 | 298 |
| email-display-name | `label:any:graphemes=..64` | 4717 | 999 | 0.4 | 0.2 |
| email-subject | `label:any:graphemes=..200` | 5000 | 963 | · | 37 |
| filename | `label:any` | 12215 | 1000 | · | · |
| llm-user-turn | `source:any` | 8000 | 999 | · | 1.4 |
| person-name | `label:any:graphemes=1..64` | 21000 | 998 | 0.2 | 1.3 |
| person-name | `label:latin-text:graphemes=1..64` | 16200 | 999 | · | 0.6 |
| post-body | `prose:any:line-end-whitespace=permit` | 6000 | 100 | 875 | 25 |
| post-title | `label:any:graphemes=1..200` | 6000 | 996 | 3.0 | 0.8 |
| postal-address | `prose:any:graphemes=1..500` | 478 | 1000 | · | · |
<!-- END TABLE: outcomes -->

## Per field

Each table gives samples and samples per thousand for each outcome and rule, then the dispositions, then the outcome per source where there are several.

### Person names

<!-- BEGIN TABLE: field-person-name -->
`label:any:graphemes=1..64`, 21000 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 20967 | 998 |
| Repaired | 5 | 0.2 |
| Refused | 28 | 1.3 |
| repaired by `paste-debris` | 5 | 0.2 |
| refused by `mixed-script-words` | 12 | 0.6 |
| refused by `repeated-spaces` | 9 | 0.4 |
| refused by `direction-marks` | 4 | 0.2 |
| refused by `detached-marks` | 1 | 0.05 |
| refused by `invisibles` | 1 | 0.05 |
| refused by `limit:max:graphemes` | 1 | 0.05 |
| refused by `private-use` | 1 | 0.05 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `repeated-spaces-in-label` | refused | false-refusal | 8 |
| `ossetian-latin-ae` | refused | false-refusal | 6 |
| `homoglyph-typo` | refused | real | 5 |
| `names-stray-direction-mark` | refused | real | 4 |
| `long-full-name` | refused | false-refusal | 1 |
| `names-detached-mark` | refused | real | 1 |
| `names-private-use` | refused | real | 1 |
| `names-stray-joiner` | refused | real | 1 |
| `palochka-as-latin-i` | refused | false-refusal | 1 |
| `paste-debris-removed` | repaired | real | 5 |

`label:latin-text:graphemes=1..64`, 16200 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 16190 | 999 |
| Repaired | 0 | · |
| Refused | 10 | 0.6 |
| refused by `repeated-spaces` | 4 | 0.2 |
| refused by `direction-marks` | 3 | 0.2 |
| refused by `repertoire` | 2 | 0.1 |
| refused by `limit:max:graphemes` | 1 | 0.06 |
| refused by `mixed-script-words` | 1 | 0.06 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `repeated-spaces-in-label` | refused | false-refusal | 4 |
| `names-stray-direction-mark` | refused | real | 3 |
| `homoglyph-typo` | refused | real | 1 |
| `long-full-name` | refused | false-refusal | 1 |
| `modifier-prime-romanization` | refused | false-refusal | 1 |
<!-- END TABLE: field-person-name -->

### Email display names

<!-- BEGIN TABLE: field-email-display-name -->
`label:any:graphemes=..64`, 4717 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 4714 | 999 |
| Repaired | 2 | 0.4 |
| Refused | 1 | 0.2 |
| repaired by `outer-whitespace` | 2 | 0.4 |
| refused by `limit:max:graphemes` | 1 | 0.2 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `enron-x400-address` | refused | noise | 1 |
| `outer-whitespace` | repaired | real | 2 |
<!-- END TABLE: field-email-display-name -->

### Email subjects

<!-- BEGIN TABLE: field-email-subject -->
`label:any:graphemes=..200`, 5000 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 4817 | 963 |
| Repaired | 0 | · |
| Refused | 183 | 37 |
| refused by `repeated-spaces` | 171 | 34 |
| refused by `controls-except-lf` | 22 | 4.4 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `repeated-spaces-in-label` | refused | false-refusal | 153 |
| `enron-fold-whitespace` | refused | noise | 13 |
| `enron-wrapped-tab` | refused | noise | 10 |
| `enron-converted-controls` | refused | noise | 4 |
| `enron-fold-tab` | refused | noise | 3 |
<!-- END TABLE: field-email-subject -->

### Email bodies

<!-- BEGIN TABLE: field-email-body -->
`prose:any:line-end-whitespace=permit`, 5000 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 3501 | 700 |
| Repaired | 9 | 1.8 |
| Refused | 1490 | 298 |
| repaired by `cr` | 9 | 1.8 |
| refused by `controls-except-lf` | 1490 | 298 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `tab-in-prose` | refused | false-refusal | 1342 |
| `enron-converted-controls` | refused | noise | 148 |
| `crlf-from-forms` | repaired | real | 9 |
<!-- END TABLE: field-email-body -->

### Comments

<!-- BEGIN TABLE: field-comment -->
`prose:any:line-end-whitespace=permit`, 6000 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 5970 | 995 |
| Repaired | 3 | 0.5 |
| Refused | 27 | 4.5 |
| repaired by `non-nfc` | 2 | 0.3 |
| repaired by `paste-debris` | 1 | 0.2 |
| refused by `nonstandard-separators` | 15 | 2.5 |
| refused by `invisibles` | 12 | 2.0 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `ideographic-space-in-prose` | refused | false-refusal | 12 |
| `stackexchange-break-pairs` | refused | noise | 12 |
| `fullwidth-space-in-code` | refused | real | 3 |
| `nfc-decomposed` | repaired | real | 2 |
| `paste-debris-removed` | repaired | real | 1 |

| Source | Samples | Unchanged | Repaired | Refused |
| --- | ---: | ---: | ---: | ---: |
| `german.stackexchange.com` | 3000 | 999 | 0.7 | · |
| `ja.stackoverflow.com` | 3000 | 991 | 0.3 | 9.0 |
<!-- END TABLE: field-comment -->

### Post bodies

<!-- BEGIN TABLE: field-post-body -->
`prose:any:line-end-whitespace=permit`, 6000 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 599 | 100 |
| Repaired | 5251 | 875 |
| Refused | 150 | 25 |
| repaired by `cr` | 5251 | 875 |
| repaired by `non-nfc` | 7 | 1.2 |
| repaired by `paste-debris` | 4 | 0.7 |
| refused by `nonstandard-separators` | 145 | 24 |
| refused by `invisibles` | 4 | 0.7 |
| refused by `replacement-characters` | 2 | 0.3 |
| refused by `bidi-controls` | 1 | 0.2 |
| refused by `detached-marks` | 1 | 0.2 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `ideographic-space-in-prose` | refused | false-refusal | 93 |
| `fullwidth-space-in-code` | refused | real | 49 |
| `stackexchange-break-pairs` | refused | noise | 3 |
| `replacement-characters` | refused | real | 2 |
| `mark-shown-alone` | refused | false-refusal | 1 |
| `pasted-bidi-embedding` | refused | real | 1 |
| `pasted-line-separator` | refused | real | 1 |
| `crlf-from-forms` | repaired | real | 5251 |
| `nfc-decomposed` | repaired | real | 7 |
| `paste-debris-removed` | repaired | real | 4 |

| Source | Samples | Unchanged | Repaired | Refused |
| --- | ---: | ---: | ---: | ---: |
| `german.stackexchange.com` | 3000 | 147 | 852 | 0.7 |
| `ja.stackoverflow.com` | 3000 | 52 | 898 | 49 |
<!-- END TABLE: field-post-body -->

### Post titles

<!-- BEGIN TABLE: field-post-title -->
`label:any:graphemes=1..200`, 6000 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 5977 | 996 |
| Repaired | 18 | 3.0 |
| Refused | 5 | 0.8 |
| repaired by `space-variants` | 9 | 1.5 |
| repaired by `non-nfc` | 3 | 0.5 |
| repaired by `apostrophe-variants` | 2 | 0.3 |
| repaired by `soft-hyphens` | 2 | 0.3 |
| repaired by `paste-debris` | 1 | 0.2 |
| repaired by `word-joiners` | 1 | 0.2 |
| refused by `styled-alphanumerics` | 3 | 0.5 |
| refused by `repeated-spaces` | 2 | 0.3 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `circled-digits-in-title` | refused | false-refusal | 3 |
| `repeated-spaces-in-label` | refused | false-refusal | 2 |
| `ideographic-space-flattened` | repaired | wrong-repair | 7 |
| `nfc-decomposed` | repaired | real | 3 |
| `acute-for-apostrophe` | repaired | real | 2 |
| `no-break-space-flattened` | repaired | real | 2 |
| `soft-hyphens-removed` | repaired | real | 2 |
| `paste-debris-removed` | repaired | real | 1 |
| `word-joiner-removed` | repaired | real | 1 |

| Source | Samples | Unchanged | Repaired | Refused |
| --- | ---: | ---: | ---: | ---: |
| `german.stackexchange.com` | 3000 | 996 | 3.7 | 0.7 |
| `ja.stackoverflow.com` | 3000 | 997 | 2.3 | 1.0 |
<!-- END TABLE: field-post-title -->

### Commit subjects

<!-- BEGIN TABLE: field-commit-subject -->
`label:any`, 9469 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 9426 | 995 |
| Repaired | 7 | 0.7 |
| Refused | 36 | 3.8 |
| repaired by `outer-whitespace` | 7 | 0.7 |
| refused by `repeated-spaces` | 33 | 3.5 |
| refused by `mixed-script-words` | 2 | 0.2 |
| refused by `controls-except-lf` | 1 | 0.1 |
| refused by `detached-marks` | 1 | 0.1 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `repeated-spaces-in-label` | refused | false-refusal | 33 |
| `cross-script-identifier` | refused | false-refusal | 1 |
| `homoglyph-typo` | refused | real | 1 |
| `tab-in-label` | refused | false-refusal | 1 |
| `outer-whitespace` | repaired | real | 7 |

| Source | Samples | Unchanged | Repaired | Refused |
| --- | ---: | ---: | ---: | ---: |
| `flagship` | 7122 | 995 | 1.0 | 3.8 |
| `unicode` | 2347 | 996 | · | 3.8 |
<!-- END TABLE: field-commit-subject -->

### Commit messages

<!-- BEGIN TABLE: field-commit-message -->
`prose:any`, 9469 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 8633 | 912 |
| Repaired | 49 | 5.2 |
| Refused | 787 | 83 |
| repaired by `cr` | 36 | 3.8 |
| repaired by `line-end-whitespace` | 13 | 1.4 |
| repaired by `non-nfc` | 1 | 0.1 |
| refused by `controls-except-lf` | 786 | 83 |
| refused by `detached-marks` | 1 | 0.1 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `tab-in-prose` | refused | false-refusal | 786 |
| `mark-shown-alone` | refused | false-refusal | 1 |
| `crlf-from-forms` | repaired | real | 36 |
| `trailing-whitespace` | repaired | real | 13 |
| `nfc-singleton-cited` | repaired | wrong-repair | 1 |

| Source | Samples | Unchanged | Repaired | Refused |
| --- | ---: | ---: | ---: | ---: |
| `flagship` | 7122 | 885 | 4.9 | 110 |
| `unicode` | 2347 | 993 | 6.0 | 1.3 |
<!-- END TABLE: field-commit-message -->

### File names

<!-- BEGIN TABLE: field-filename -->
`label:any`, 12215 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 12215 | 1000 |
| Repaired | 0 | · |
| Refused | 0 | · |

| Source | Samples | Unchanged | Repaired | Refused |
| --- | ---: | ---: | ---: | ---: |
| `flagship` | 4296 | 1000 | · | · |
| `unicode` | 7919 | 1000 | · | · |
<!-- END TABLE: field-filename -->

### Postal addresses

<!-- BEGIN TABLE: field-postal-address -->
`prose:any:graphemes=1..500`, 478 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 478 | 1000 |
| Repaired | 0 | · |
| Refused | 0 | · |
<!-- END TABLE: field-postal-address -->

### Chatbot user turns

<!-- BEGIN TABLE: field-llm-user-turn -->
`source:any`, 8000 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 7989 | 999 |
| Repaired | 0 | · |
| Refused | 11 | 1.4 |
| refused by `source-controls` | 4 | 0.5 |
| refused by `invisibles` | 3 | 0.4 |
| refused by `nonstandard-separators` | 3 | 0.4 |
| refused by `soft-hyphens` | 1 | 0.1 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `pasted-pdf-control` | refused | real | 4 |
| `pasted-invisible` | refused | real | 3 |
| `pasted-line-separator` | refused | real | 3 |
| `pasted-soft-hyphen` | refused | real | 1 |
<!-- END TABLE: field-llm-user-turn -->

## Reproduce

From the root of a repository checkout, fetch the sources by hash once, then run offline; the second command reads the downloads only inside a Podman container with no network. [fields.py](../../../tools/fields/fields.py)

```sh
uv run --no-project python -I text-policy/tools/fields/fields.py fetch --cache DIR
uv run --offline --no-project python -I text-policy/tools/fields/fields.py run --cache DIR --repo-corpus ROOT
```
