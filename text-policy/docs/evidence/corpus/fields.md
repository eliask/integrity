# What field policies do to real values

On 93,348 real values of twelve kinds of field, the field policies refuse almost nothing a person wrote except one class: `prose` refuses the ideographic space that Japanese input methods type beside Latin words, in 31 per thousand Japanese Stack Overflow posts and 4 per thousand comments. A Japanese forum field that must take them permits `ideographic-space` (`prose:any:ideographic-space=permit`), which keeps U+3000 and changes nothing else. Every other class of legitimate text the policies refuse or wrongly repair is at most 0.4 per thousand samples of a field; the remaining refusals are real problems or damage in the source.

## Findings

**Tabs and repeated spaces.** `prose` passes U+0009 CHARACTER TABULATION and refuses the other control characters (`controls-except-tab-lf`), so no commit message and no Enron email body was refused for a tab: GCC's tab-indented ChangeLog entries, forwarded headers, quoted text and tables pass. `label` writes one space for each run of two or more spaces (`repeated-spaces`) and for each tab (`controls-except-lf`), as a one-line display shows them: it repaired runs in 171 of 5,000 email subjects, 32 of 9,469 commit subjects, 8 of 21,000 person names and 2 of 6,000 post titles, from report generators, typing slips and header folding, and tabs in 18 email subjects and 1 commit subject, between a product and its version or where an earlier mail system wrapped the subject.

**The ideographic space beside Latin words.** Japanese input methods type U+3000 IDEOGRAPHIC SPACE for the space bar in Japanese input mode, so Japanese writers put it between Latin words, before code names and at the start of an indented line. `ideographic-space` refuses it under `prose` when no East Asian letter, listed punctuation or fullwidth form touches it, and replaces it with an ordinary space under `label`; permitting the rule keeps it in both, and U+2028, U+2029 and the Ogham space stay refused. It refused 93 of 3,000 Japanese Stack Overflow posts and 12 of 3,000 comments for U+3000 in sentences, and flattened it in 7 of 3,000 titles, as in "Python", U+3000, "venv". A further 52 posts and comments had it inside code, where it breaks a command a reader copies: a real problem. Judging U+3000 by whether its line holds an East Asian letter would pass 54 of the 105 refused posts and comments; in the other 51, some U+3000 stands on a line with no East Asian letter. The rule still judges it by its neighbours.

**Lookalike letters that are orthography.** `mixed-script-words` refused 6 of 60 sampled Ossetian person names, which write the Cyrillic letter U+04D5 with the identical Latin U+00E6 LATIN SMALL LETTER AE, and 1 Chechen name that writes the palochka (U+04C0) as Latin capital I. No orthography reference, CLDR or Unicode document found states that these writers substitute the Latin letters: the Unicode names list and confusable data say only that the letters look alike, which is also what makes a substitution a spoof, so the policies still refuse these names. The other 5 mixed-script names are real substitutions, such as Cyrillic a and o in a Latin name.

**Smaller classes.**
- `detached-marks` refused an umlaut written after a hyphen in the dictionary notation of a German plural: a mark has a base only on a letter, number or symbol, or on U+00A0 NO-BREAK SPACE or U+25CC DOTTED CIRCLE, where the Unicode Standard shows a mark alone. A no-break space directly before a mark is that mark's base, so `label` keeps it, as under the Telugu vowel sign a Unicode tools commit subject names.
- `non-nfc` replaced U+0387 GREEK ANO TELEIA with U+00B7 in a commit message about U+0387: canonically equivalent, but no longer the character it names.

**Titles.** The post title field is `label` with `styled-alphanumerics` permitted, so circled digits numbering steps in Japanese titles and a cited double-struck Z pass; a title gives up only the check against names spelled in styled lookalike letters. No title was refused.

**Real problems.** In 8,000 user turns sent to a chatbot, `source` refused 11, each for something pasted: 4 controls from PDFs where a hyphen was, as in "bio", U+0002, "logical"; 3 with zero-width spaces or a byte-order mark; 3 with U+2028 LINE SEPARATOR used as a line break; and 1 soft hyphen. The language-model recipe's cleaning, which deletes paste debris, soft hyphens and controls and writes LF for U+2028, passes 10 of them; the byte-order mark inside a sentence is still refused. Person names held 12 real problems in 21,000: direction marks at the edge of a label, lookalike letters, a doubled joiner, a stray Sinhala sign and a private-use character standing for an unencoded Han character. [Check text for a language model](../../recipes.md#check-text-for-a-language-model)

**Repairs.** `cr` repaired 5,251 of 6,000 Stack Exchange post bodies (875 per thousand), because browsers submit form text with CRLF; that is what the repair is for. The other repairs remove trailing spaces, compose decomposed letters, and delete zero-width spaces copied from documentation and soft hyphens copied from a dictionary page.

**No refusals.** No file name of 12,215 from 35 repositories and no formatted postal address of 478 from 251 countries was refused or repaired. `label` checks a file name's text only: a path grammar must still refuse `/` and NUL, `.` and `..`, a leading `-` where a name meets a command line, Windows device names and trailing dots and spaces, and must refuse rather than repair `non-nfc`, since renaming a file breaks what refers to it. In the sample, 64 names start with a dot and 49 contain a space.

**Source damage.** 150 email bodies and 4 subjects hold C0 controls that CMU's copy of the Enron corpus put where a non-ASCII character was: U+0001 before a comma where an apostrophe belongs, U+000F for n with tilde, U+0007 for bullets. 15 Japanese Stack Overflow texts hold U+200C U+200B pairs in the middle of long words and identifiers, always as a pair and often inside a word no writer would split, so they were added after typing.

## What the extension shows

The review warned for 6 or fewer samples per thousand in every field except Enron email bodies, where the converted controls give 30 per thousand, and Stack Exchange posts, where the ideographic spaces give 28. Of its 21 mixed-script warnings on chatbot turns, 7 are real lookalike letters, such as a Latin c in a Russian surname; 10 are words of two scripts run together, from a missing space, a space lost in PDF extraction or a Russian suffix on a Latin acronym; and 4 are maths variables side by side, such as V followed by omega. Its styled-letter warnings in posts are circled digits numbering steps in Japanese and a superscript h in a reconstructed Proto-Indo-European form.

Samples warned per thousand, and the warnings found in most samples.

<!-- BEGIN TABLE: review -->
| Field | Most frequent warnings | Samples | Warned |
| --- | --- | ---: | ---: |
| comment | `separator` 15, `zero-width-space` 13, `joiner` 12 | 6000 | 6.0 |
| commit-message | `mixed-script-word` 3, `styled-letter` 1, `zero-width-space` 1 | 9469 | 0.5 |
| commit-subject | `mixed-script-word` 1 | 9469 | 0.1 |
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
| commit-message | `prose:any` | 9469 | 995 | 5.3 | · |
| commit-subject | `label:any` | 9469 | 996 | 4.2 | 0.1 |
| email-body | `prose:any:line-end-whitespace=permit` | 5000 | 957 | 13 | 30 |
| email-display-name | `label:any:graphemes=..64` | 4717 | 999 | 0.4 | 0.2 |
| email-subject | `label:any:graphemes=..200` | 5000 | 963 | 36 | 0.8 |
| filename | `label:any` | 12215 | 1000 | · | · |
| llm-user-turn | `source:any` | 8000 | 999 | · | 1.4 |
| person-name | `label:any:graphemes=1..128` | 21000 | 998 | 0.6 | 0.9 |
| person-name | `label:latin-text:graphemes=1..128` | 16200 | 1000 | 0.2 | 0.2 |
| post-body | `prose:any:line-end-whitespace=permit` | 6000 | 100 | 875 | 25 |
| post-title | `label:any:graphemes=1..200,styled-alphanumerics=permit` | 6000 | 997 | 3.3 | · |
| postal-address | `prose:any:graphemes=1..500` | 478 | 1000 | · | · |
<!-- END TABLE: outcomes -->

## Per field

Each table gives samples and samples per thousand for each outcome and rule, then the dispositions, then the outcome per source where there are several.

### Person names

<!-- BEGIN TABLE: field-person-name -->
`label:any:graphemes=1..128`, 21000 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 20968 | 998 |
| Repaired | 13 | 0.6 |
| Refused | 19 | 0.9 |
| repaired by `repeated-spaces` | 8 | 0.4 |
| repaired by `paste-debris` | 5 | 0.2 |
| refused by `mixed-script-words` | 12 | 0.6 |
| refused by `direction-marks` | 4 | 0.2 |
| refused by `detached-marks` | 1 | 0.05 |
| refused by `invisibles` | 1 | 0.05 |
| refused by `private-use` | 1 | 0.05 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `ossetian-latin-ae` | refused | false-refusal | 6 |
| `homoglyph-typo` | refused | real | 5 |
| `names-stray-direction-mark` | refused | real | 4 |
| `names-detached-mark` | refused | real | 1 |
| `names-private-use` | refused | real | 1 |
| `names-stray-joiner` | refused | real | 1 |
| `palochka-as-latin-i` | refused | false-refusal | 1 |
| `repeated-spaces-collapsed` | repaired | real | 8 |
| `paste-debris-removed` | repaired | real | 5 |

`label:latin-text:graphemes=1..128`, 16200 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 16192 | 1000 |
| Repaired | 4 | 0.2 |
| Refused | 4 | 0.2 |
| repaired by `repeated-spaces` | 4 | 0.2 |
| refused by `direction-marks` | 3 | 0.2 |
| refused by `mixed-script-words` | 1 | 0.06 |
| refused by `repertoire` | 1 | 0.06 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `names-stray-direction-mark` | refused | real | 3 |
| `homoglyph-typo` | refused | real | 1 |
| `repeated-spaces-collapsed` | repaired | real | 4 |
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
| Repaired | 179 | 36 |
| Refused | 4 | 0.8 |
| repaired by `repeated-spaces` | 171 | 34 |
| repaired by `controls-except-lf` | 18 | 3.6 |
| refused by `controls-except-lf` | 4 | 0.8 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `enron-converted-controls` | refused | noise | 4 |
| `repeated-spaces-collapsed` | repaired | real | 171 |
| `tab-in-label-replaced` | repaired | real | 18 |
<!-- END TABLE: field-email-subject -->

### Email bodies

<!-- BEGIN TABLE: field-email-body -->
`prose:any:line-end-whitespace=permit`, 5000 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 4785 | 957 |
| Repaired | 65 | 13 |
| Refused | 150 | 30 |
| repaired by `cr` | 65 | 13 |
| refused by `controls-except-tab-lf` | 150 | 30 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `enron-converted-controls-in-bodies` | refused | noise | 150 |
| `crlf-from-forms` | repaired | real | 65 |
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
| refused by `ideographic-space` | 15 | 2.5 |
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
| refused by `ideographic-space` | 144 | 24 |
| refused by `invisibles` | 3 | 0.5 |
| refused by `nonstandard-separators` | 3 | 0.5 |
| refused by `replacement-characters` | 2 | 0.3 |
| refused by `detached-marks` | 1 | 0.2 |
| refused by `direction-embeddings` | 1 | 0.2 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `ideographic-space-in-prose` | refused | false-refusal | 93 |
| `fullwidth-space-in-code` | refused | real | 47 |
| `pasted-line-separator` | refused | real | 3 |
| `stackexchange-break-pairs` | refused | noise | 3 |
| `replacement-characters` | refused | real | 2 |
| `mark-shown-alone` | refused | false-refusal | 1 |
| `pasted-bidi-embedding` | refused | real | 1 |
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
`label:any:graphemes=1..200,styled-alphanumerics=permit`, 6000 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 5980 | 997 |
| Repaired | 20 | 3.3 |
| Refused | 0 | · |
| repaired by `ideographic-space` | 7 | 1.2 |
| repaired by `non-nfc` | 3 | 0.5 |
| repaired by `apostrophe-variants` | 2 | 0.3 |
| repaired by `repeated-spaces` | 2 | 0.3 |
| repaired by `soft-hyphens` | 2 | 0.3 |
| repaired by `space-variants` | 2 | 0.3 |
| repaired by `paste-debris` | 1 | 0.2 |
| repaired by `word-joiners` | 1 | 0.2 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `ideographic-space-flattened` | repaired | wrong-repair | 7 |
| `nfc-decomposed` | repaired | real | 3 |
| `acute-for-apostrophe` | repaired | real | 2 |
| `no-break-space-flattened` | repaired | real | 2 |
| `repeated-spaces-collapsed` | repaired | real | 2 |
| `soft-hyphens-removed` | repaired | real | 2 |
| `paste-debris-removed` | repaired | real | 1 |
| `word-joiner-removed` | repaired | real | 1 |

| Source | Samples | Unchanged | Repaired | Refused |
| --- | ---: | ---: | ---: | ---: |
| `german.stackexchange.com` | 3000 | 996 | 4.0 | · |
| `ja.stackoverflow.com` | 3000 | 997 | 2.7 | · |
<!-- END TABLE: field-post-title -->

### Commit subjects

<!-- BEGIN TABLE: field-commit-subject -->
`label:any`, 9469 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 9428 | 996 |
| Repaired | 40 | 4.2 |
| Refused | 1 | 0.1 |
| repaired by `repeated-spaces` | 32 | 3.4 |
| repaired by `outer-whitespace` | 8 | 0.8 |
| repaired by `controls-except-lf` | 1 | 0.1 |
| refused by `mixed-script-words` | 1 | 0.1 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `homoglyph-typo` | refused | real | 1 |
| `repeated-spaces-collapsed` | repaired | real | 32 |
| `outer-whitespace` | repaired | real | 8 |
| `tab-in-label-replaced` | repaired | real | 1 |

| Source | Samples | Unchanged | Repaired | Refused |
| --- | ---: | ---: | ---: | ---: |
| `flagship` | 7122 | 995 | 4.8 | · |
| `unicode` | 2347 | 997 | 2.6 | 0.4 |
<!-- END TABLE: field-commit-subject -->

### Commit messages

<!-- BEGIN TABLE: field-commit-message -->
`prose:any`, 9469 samples:

| Outcome | Samples | Per thousand |
| --- | ---: | ---: |
| Unchanged | 9419 | 995 |
| Repaired | 50 | 5.3 |
| Refused | 0 | · |
| repaired by `cr` | 36 | 3.8 |
| repaired by `line-end-whitespace` | 13 | 1.4 |
| repaired by `non-nfc` | 1 | 0.1 |
| repaired by `paste-debris` | 1 | 0.1 |

| Disposition | Samples | Kind | Count |
| --- | --- | --- | ---: |
| `crlf-from-forms` | repaired | real | 36 |
| `trailing-whitespace` | repaired | real | 13 |
| `nfc-singleton-cited` | repaired | wrong-repair | 1 |
| `paste-debris-removed` | repaired | real | 1 |

| Source | Samples | Unchanged | Repaired | Refused |
| --- | ---: | ---: | ---: | ---: |
| `flagship` | 7122 | 995 | 5.1 | · |
| `unicode` | 2347 | 994 | 6.0 | · |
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
