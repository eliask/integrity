# Coverage audit for edition u18.0r1

Every one of the 1,112,064 Unicode scalar values has exactly one `General_Category`, one raw `Script` and a nonempty `Script_Extensions` set. Every population that inspection reports now has a reviewed disposition, which the gate re-checks against the engine on each commit. The gaps that remain are listed under [Deferred](#deferred). Fullwidth lookalikes, mixed digit sets and a Braille blank inside a word pass every preset today.

## How the audit works

`text-inspect facts --inventory` inspects every scalar value as a one-scalar text and writes [inventory.json](inventory.json). Each scalar feature gets a population of scalar values with the feature. Each rule, pack and exemption gets its singleton population: the scalars it reports when the scalar is the whole text. For a rule that looks only at the scalar, such as `controls`, that is the rule's whole population. For a contextual rule such as `invisibles` it describes only the scalar on its own, since the same scalar can pass or match next to other text. Each population is stored with its count, its number of ranges and a fingerprint. The fingerprint is the SHA-256 of its range listing, one `START..END` line per range in uppercase hexadecimal.

The gate holds the audit in four ways. The test `committed_inventory_is_reproducible` regenerates the inventory and compares it byte for byte. `category_script_and_extension_counts_match_the_ucd_files` recounts categories, scripts and script extensions from the pinned UCD files with its own parser. The catalogue checker recomputes each relation in [dispositions.toml](../dispositions.toml) from the inventory. It also fails when a population or catalogue rule lacks a disposition, when a cited test is missing, or when a deferred predicate becomes inspectable. [Inventory test](../../tests/coverage_inventory.rs) · [Catalogue checker](../../../scripts/check-policy-catalogue.py)

To list a population's ranges, pass its ID: `text-inspect facts --ranges prop/gc/Cf`. After a Unicode or definition change, regenerate the inventory, review its diff and run the checker with `--write` to update the tables below.

```sh
cargo run --release --locked -p text-policy --bin text-inspect -- facts --inventory \
  > text-policy/coverage/u18.0r1/inventory.json
uv run --offline --no-project python -I scripts/check-policy-catalogue.py --write
```

## Totals

<!-- BEGIN TABLE: coverage-totals -->
| Population | Scalars |
| --- | ---: |
| Scalar values | 1,112,064 |
| Assigned (General_Category other than Cn) | 310,341 |
| Unassigned (Cn), matched by `unassigned` | 801,723 |
| Noncharacters, part of Cn | 66 |
| `Class::Unassigned`: Cn without noncharacters | 801,657 |
| Private use (Co) | 137,468 |
| Format (Cf) | 170 |
| Default_Ignorable_Code_Point | 4,174 |
| General_Category values with scalars | 29 of 29 |
| Raw Script values with scalars | 178 of 179 |
| Script_Extensions memberships | 1,113,127 |
<!-- END TABLE: coverage-totals -->

## Classes

The crate's `Class` vocabulary names the scalars that inspection observations describe. Each class has the same population as one inspection feature except `Class::Unassigned`. It leaves out the 66 noncharacters, which are unassigned (`Cn`) and which `unassigned` matches, so inspection reports them as `prop/Noncharacter_Code_Point` rather than as a separate class.

<!-- BEGIN TABLE: coverage-classes -->
| Class | Name | Scalars | Same population as |
| --- | --- | ---: | --- |
| `class/Control` | Cc | 65 | `prop/gc/Cc@1` |
| `class/Format` | Cf | 170 | `prop/gc/Cf@1` |
| `class/WhiteSpace` | White_Space | 25 | `prop/White_Space@1` |
| `class/BidiControl` | Bidi_Control | 12 | `prop/Bidi_Control@1` |
| `class/JoinControl` | Join_Control | 2 | `prop/Join_Control@1` |
| `class/VariationSelector` | Variation_Selector | 260 | `prop/Variation_Selector@1` |
| `class/DefaultIgnorable` | Default_Ignorable_Code_Point | 4,174 | `prop/Default_Ignorable_Code_Point@1` |
| `class/TagPayload` | Tag_Payload | 95 | `scalar/tag-payload@1` |
| `class/LanguageTag` | Language_Tag | 1 | `scalar/language-tag@1` |
| `class/CancelTag` | Cancel_Tag | 1 | `scalar/cancel-tag@1` |
| `class/PrivateUse` | Co | 137,468 | `prop/gc/Co@1` |
| `class/Noncharacter` | Noncharacter_Code_Point | 66 | `prop/Noncharacter_Code_Point@1` |
| `class/Unassigned` | Cn | 801,657 | none |
<!-- END TABLE: coverage-classes -->

## What each rule matches alone

Rules whose matches depend on neighbours, such as `repeated-spaces`, match nothing alone. The exemptions are empty by definition, because only a neighbour can supply their context. A pack row counts the scalars the pack refuses on their own.

<!-- BEGIN TABLE: coverage-singletons -->
| Feature | Scalars alone | Ranges | Largest categories |
| --- | ---: | ---: | --- |
| `rule/tag-payloads@1` | 95 | 1 | Cf 95 |
| `rule/emoji@1` | 1,202 | 79 | So 1,195, Sk 5, Sm 2 |
| `rule/direction-overrides@1` | 2 | 1 | Cf 2 |
| `rule/direction-marks@1` | 3 | 2 | Cf 3 |
| `rule/invisibles@1` | 316 | 18 | Mn 263, Cf 49, Lo 4 |
| `rule/controls@1` | 65 | 2 | Cc 65 |
| `rule/controls-except-tab-lf@1` | 63 | 3 | Cc 63 |
| `rule/controls-except-lf@1` | 64 | 3 | Cc 64 |
| `rule/styled-alphanumerics@1` | 2,218 | 127 | So 558, Ll 505, Lu 467, Lm 320 |
| `rule/width-forms@1` | 224 | 8 | Lo 106, Ll 26, Lu 26, Po 18 |
| `rule/private-use@1` | 137,468 | 3 | Co 137,468 |
| `rule/unassigned@1` | 801,723 | 735 | Cn 801,723 |
| `rule/object-replacements@1` | 1 | 1 | So 1 |
| `rule/non-nfc@1` | 1,120 | 73 | Lo 1,061, Mn 15, So 13, Ll 10 |
| `rule/cr@1` | 1 | 1 | Cc 1 |
| `rule/line-breaks@1` | 7 | 3 | Cc 5, Zl 1, Zp 1 |
| `rule/soft-hyphens@1` | 1 | 1 | Cf 1 |
| `rule/paste-debris@1` | 4 | 3 | Cf 4 |
| `rule/space-variants@1` | 14 | 4 | Zs 14 |
| `rule/hyphen-variants@1` | 2 | 1 | Pd 2 |
| `rule/nonstandard-separators@1` | 3 | 2 | Zl 1, Zp 1, Zs 1 |
| `rule/line-end-whitespace@1` | 17 | 7 | Zs 16, Cc 1 |
| `rule/outer-whitespace@1` | 19 | 8 | Zs 16, Cc 3 |
| `rule/repeated-spaces@1` | 0 | 0 |  |
| `rule/detached-marks@1` | 2,584 | 334 | Mn 2,090, Mc 477, Me 13, Lm 2 |
| `rule/excessive-marks@1` | 0 | 0 |  |
| `rule/blank@1` | 4,203 | 26 | Cn 3,769, Mn 263, Cf 138, Zs 17 |
| `rule/blank-substitutes@1` | 4 | 3 | Lo 2, So 2 |
| `rule/mixed-script-words@1` | 0 | 0 |  |
| `rule/latin-ligatures@1` | 7 | 1 | Ll 7 |
| `rule/word-joiners@1` | 0 | 0 |  |
| `rule/source-controls@1` | 62 | 4 | Cc 62 |
| `rule/replacement-characters@1` | 1 | 1 | So 1 |
| `rule/apostrophe-variants@1` | 0 | 0 |  |
| `rule/ideographic-space@1` | 1 | 1 | Zs 1 |
| `rule/direction-isolates@1` | 4 | 1 | Cf 4 |
| `rule/direction-embeddings@1` | 3 | 1 | Cf 3 |
| `repertoire/arabic-script@1` | 1,111,657 | 111 | Cn 801,723, Lo 153,241, Co 137,468, So 7,535 |
| `repertoire/cyrillic-text@1` | 1,111,658 | 89 | Cn 801,723, Lo 153,396, Co 137,468, So 7,535 |
| `repertoire/east-asian-text@1` | 1,076,973 | 3,094 | Cn 801,723, Co 137,468, Lo 118,666, So 7,533 |
| `repertoire/greek-text@1` | 1,111,569 | 116 | Cn 801,723, Lo 153,396, Co 137,468, So 7,535 |
| `repertoire/latin-text@1` | 1,110,502 | 108 | Cn 801,723, Lo 153,377, Co 137,468, So 7,535 |
| `exempt/invisibles@1/virama-joiner` | 0 | 0 |  |
| `exempt/invisibles@1/joining-zwnj` | 0 | 0 |  |
| `exempt/invisibles@1/word-break-zwsp` | 0 | 0 |  |
| `exempt/invisibles@1/registered-variation` | 0 | 0 |  |
| `exempt/invisibles@1/emoji-sequence` | 0 | 0 |  |
| `exempt/invisibles@1/joining-form-zwj` | 0 | 0 |  |
| `exempt/invisibles@1/jamo-separator` | 0 | 0 |  |
| `exempt/invisibles@1/reordering-cgj` | 0 | 0 |  |
| `exempt/invisibles@1/meteg-joiner` | 0 | 0 |  |
| `exempt/invisibles@1/arabic-ligature-control` | 0 | 0 |  |
| `exempt/invisibles@1/indic-ligature-control` | 0 | 0 |  |
| `exempt/invisibles@1/vowel-separator` | 0 | 0 |  |
<!-- END TABLE: coverage-singletons -->

## Dispositions

A relation compares the predicate's population with the rule's population above. `subset` means every scalar of the predicate matches the rule alone, and `superset` means the rule matches only part of the predicate. `conditional` means context decides, through the named mechanism. A family such as `script/sc/*` covers every population whose ID starts that way.

<!-- BEGIN TABLE: coverage-dispositions -->
| Predicate | Scalars | Kind | Rule | Relation | Note |
| --- | ---: | --- | --- | --- | --- |
| `prop/gc/*` | 29 populations | described |  |  | Every General_Category value is counted per text; a category alone restricts nothing. |
| `script/sc/*` | 179 populations | described |  |  | Raw Script values describe text. Script alone imposes no field restriction. |
| `script/scx/*` | 179 populations | described |  |  | Script_Extensions memberships describe which writing systems can use a character. |
| `class/*` | 13 populations | described |  |  | The crate's Class vocabulary. Each class equals a property feature except Class::Unassigned, which is Cn without the noncharacters. |
| `prop/gc/Cc@1` | 65 | rule | `controls@1` | exact |  |
| `prop/gc/Cc@1` | 65 | rule | `controls-except-lf@1` | superset | LF passes. |
| `prop/gc/Cc@1` | 65 | rule | `controls-except-tab-lf@1` | superset | TAB and LF pass; CR passes inside CRLF. |
| `prop/gc/Cc@1` | 65 | rule | `controls-except-tab-lf@1` | conditional: [crlf](#mechanisms) |  |
| `prop/gc/Cc@1` | 65 | rule | `source-controls@1` | superset | TAB and LF pass; CR passes inside CRLF; U+000C passes alone on its line, as it is when it is the whole text. |
| `prop/gc/Cc@1` | 65 | rule | `source-controls@1` | conditional: [page-break-line](#mechanisms) |  |
| `prop/gc/Cc@1` | 65 | rule | `cr@1` | superset | CR alone or in CRLF. |
| `prop/gc/Cc@1` | 65 | rule | `line-breaks@1` | overlap | LF, VT, FF, CR and NEL; CRLF counts once. |
| `prop/gc/Zl@1` | 1 | rule | `line-breaks@1` | subset |  |
| `prop/gc/Zl@1` | 1 | rule | `nonstandard-separators@1` | subset |  |
| `prop/gc/Zp@1` | 1 | rule | `nonstandard-separators@1` | subset |  |
| `prop/gc/Zs@1` | 17 | rule | `nonstandard-separators@1` | conditional: [ogham-cjk-spacing](#mechanisms) | U+1680 passes beside Ogham letters. |
| `prop/gc/Zs@1` | 17 | rule | `space-variants@1` | superset | U+0020, U+1680 and U+3000 are not variants. |
| `prop/gc/Zs@1` | 17 | rule | `ideographic-space@1` | conditional: [ogham-cjk-spacing](#mechanisms) | U+3000 passes beside CJK letters, listed punctuation, U+3007 or fullwidth forms. |
| `prop/gc/Pd@1` | 27 | rule | `hyphen-variants@1` | superset | Only U+2010 and U+2011. |
| `prop/White_Space@1` | 25 | rule | `outer-whitespace@1` | superset | TAB, LF, CR and Zs except U+1680 OGHAM SPACE MARK; U+000B, U+000C, U+0085, U+1680, U+2028 and U+2029 stay for their own rules. |
| `prop/White_Space@1` | 25 | rule | `line-end-whitespace@1` | superset | Horizontal spaces only: TAB and Zs except U+1680 OGHAM SPACE MARK. |
| `prop/White_Space@1` | 25 | rule | `repeated-spaces@1` | conditional: [whitespace-runs](#mechanisms) |  |
| `prop/White_Space@1` | 25 | rule | `blank@1` | subset | With the rule's listed blank-looking scalars, such as U+2800 and U+3164. |
| `prop/White_Space@1` | 25 | rule | `blank@1` | conditional: [whole-field-blank](#mechanisms) |  |
| `prop/Bidi_Control@1` | 12 | rule | `direction-overrides@1` | superset | U+202D and U+202E; isolates, embeddings and direction marks have rules of their own. |
| `prop/Bidi_Control@1` | 12 | rule | `direction-isolates@1` | superset | U+2066 to U+2069; overrides, embeddings and direction marks have rules of their own. |
| `prop/Bidi_Control@1` | 12 | rule | `direction-embeddings@1` | superset | U+202A, U+202B and U+202C, which closes embeddings and overrides alike; the other Bidi_Control scalars have rules of their own. |
| `prop/Bidi_Control@1` | 12 | rule | `direction-marks@1` | superset | The three direction marks; the other Bidi_Control scalars are the direction-control rules'. |
| `prop/gc/Cf@1` | 170 | rule | `invisibles@1` | overlap | U+00AD has its own rule, soft-hyphens@1, every Bidi_Control scalar the direction-control rules and direction-marks@1, and the tag payload scalars tag-payloads@1. |
| `prop/Default_Ignorable_Code_Point@1` | 4,174 | rule | `invisibles@1` | overlap | The unassigned default-ignorable code points are unassigned@1's, and U+00AD has its own rule, soft-hyphens@1. |
| `prop/Default_Ignorable_Code_Point@1` | 4,174 | rule | `invisibles@1` | conditional: [invisible-contexts](#mechanisms) |  |
| `prop/Join_Control@1` | 2 | rule | `invisibles@1` | subset |  |
| `prop/Variation_Selector@1` | 260 | rule | `invisibles@1` | subset |  |
| `prop/gc/Cf@1` | 170 | rule | `soft-hyphens@1` | superset | Only U+00AD. |
| `prop/gc/Cf@1` | 170 | rule | `paste-debris@1` | superset | U+200B, U+200C, U+2060 and U+FEFF. |
| `prop/gc/Cf@1` | 170 | rule | `paste-debris@1` | conditional: [invisible-contexts](#mechanisms) | U+200B passes between Southeast Asian letters, the first of a run there. U+200C matches only beside a space, punctuation or an end of the text, with no combining mark directly after it. U+2060 matches outside word-joining context. |
| `exempt/invisibles@1/*` | 12 populations | described |  | [invisible-contexts](#mechanisms) | Each counts the format characters invisibles@1 passes in one context. Alone, no scalar has that context. |
| `scalar/tag-payload@1` | 95 | rule | `tag-payloads@1` | exact |  |
| `scalar/tag-payload@1` | 95 | rule | `tag-payloads@1` | conditional: [tag-runs](#mechanisms) |  |
| `scalar/language-tag@1` | 1 | rule | `invisibles@1` | subset |  |
| `scalar/cancel-tag@1` | 1 | rule | `invisibles@1` | subset |  |
| `prop/gc/Co@1` | 137,468 | rule | `private-use@1` | exact |  |
| `prop/gc/Cn@1` | 801,723 | rule | `unassigned@1` | exact | Includes the 66 noncharacters. |
| `class/Unassigned` | 801,657 | rule | `unassigned@1` | subset | Class::Unassigned leaves out the noncharacters that unassigned@1 matches. |
| `prop/Noncharacter_Code_Point@1` | 66 | rule | `unassigned@1` | subset |  |
| `prop/gc/So@1` | 7,561 | rule | `emoji@1` | overlap |  |
| `rule/emoji@1` | 1,202 | rule | `emoji@1` | conditional: [emoji-sequences](#mechanisms) |  |
| `rule/styled-alphanumerics@1` | 2,218 | rule | `styled-alphanumerics@1` | exact | Defined by compatibility decomposition tags, the Roman numerals U+2160 to U+217F and the enclosed and punctuated letters and digits U+2474 to U+24B5, U+1F100 to U+1F10A and U+1F110 to U+1F12A; ordinary superscripts in units match. |
| `rule/non-nfc@1` | 1,120 | rule | `non-nfc@1` | conditional: [nfc-segments](#mechanisms) |  |
| `prop/gc/Mn@1` | 2,090 | rule | `detached-marks@1` | subset |  |
| `prop/gc/Mc@1` | 477 | rule | `detached-marks@1` | subset |  |
| `prop/gc/Me@1` | 13 | rule | `detached-marks@1` | subset |  |
| `prop/gc/Mn@1` | 2,090 | rule | `detached-marks@1` | conditional: [mark-attachment](#mechanisms) |  |
| `prop/gc/Mn@1` | 2,090 | rule | `excessive-marks@1` | conditional: [mark-runs](#mechanisms) |  |
| `prop/gc/L*` | 5 populations | rule | `mixed-script-words@1` | conditional: [mixed-script-words](#mechanisms) |  |
| `repertoire/*` | 5 populations | repertoire |  | [pack-spellings](#mechanisms) | Each singleton population is every scalar the pack refuses on its own; marked spellings are sequences. |
| `prop/gc/L*` | 5 populations | unrestricted |  |  | Letters of every writing system pass an unrestricted repertoire; packs restrict them explicitly. Scope: repertoire:any. |
| `rule/replacement-characters@1` | 1 | rule | `replacement-characters@1` | exact | U+FFFD alone. |
| `rule/object-replacements@1` | 1 | rule | `object-replacements@1` | exact | U+FFFC alone. |
| `rule/blank-substitutes@1` | 4 | rule | `blank-substitutes@1` | conditional: [braille-blanks](#mechanisms) |  |
| `rule/latin-ligatures@1` | 7 | rule | `latin-ligatures@1` | exact | U+FB00 through U+FB06, the Latin ligatures of the Alphabetic Presentation Forms block. |
| `rule/apostrophe-variants@1` | 0 | rule | `apostrophe-variants@1` | conditional: [letter-neighbours](#mechanisms) | U+00B4, or U+1FFD, between two letters; alone it has no letters beside it and matches nothing. |
| `rule/word-joiners@1` | 0 | rule | `word-joiners@1` | conditional: [invisible-contexts](#mechanisms) | U+2060 between two visible characters; alone it has no neighbours, so paste-debris@1 matches it. |
| `rule/width-forms@1` | 224 | rule | `width-forms@1` | exact | The <wide> and <narrow> compatibility forms other than U+3000, which ideographic-space@1 judges in context, and U+FFA0 HALFWIDTH HANGUL FILLER, which shows nothing and is invisibles@1's. |
<!-- END TABLE: coverage-dispositions -->

## Mechanisms

A mechanism is a context that decides a match. `exercised` means tests cover it and inspection reports what it passes. `matches only` means rule matches are counted but passing contexts are not yet reported.

<!-- BEGIN TABLE: coverage-mechanisms -->
| Mechanism | Status | Facts | Evidence or need |
| --- | --- | --- | --- |
| crlf | matches only | `rule/cr@1`, `rule/line-breaks@1`, `rule/controls-except-tab-lf@1`, `rule/source-controls@1` | `worked_ledgers_all_eight_through_real_engine`, `controls_except_lf_refuses_tab_cr_and_all_cc_except_lf`. CRLF counts as one line break. |
| page-break-line | matches only | `rule/source-controls@1` | `source_controls_pass_a_form_feed_alone_on_its_line`. A U+000C between the start of the text or a line feed and a line feed, a CRLF or the end of the text. |
| whitespace-runs | exercised | `rule/line-end-whitespace@1`, `rule/outer-whitespace@1`, `rule/repeated-spaces@1` | `a_trailing_whitespace_run_counts_once_per_rule`, `line_end_whitespace_matches_every_hard_break_and_field_end` |
| whole-field-blank | exercised | `rule/blank@1` | `blank_rule_refuses_whitespace_and_enumerated_blank_fields_but_allows_empty_and_nonblank` |
| invisible-contexts | exercised | `exempt/invisibles@1/virama-joiner`, `exempt/invisibles@1/joining-zwnj`, `exempt/invisibles@1/word-break-zwsp`, `exempt/invisibles@1/registered-variation`, `exempt/invisibles@1/emoji-sequence`, `exempt/invisibles@1/jamo-separator`, `exempt/invisibles@1/reordering-cgj`, `exempt/invisibles@1/meteg-joiner`, `exempt/invisibles@1/arabic-ligature-control`, `exempt/invisibles@1/indic-ligature-control`, `exempt/invisibles@1/vowel-separator` | `every_case_has_its_reviewed_outcome`, `joiners_in_their_contexts_are_counted_by_exemption`, `zero_width_space_in_thai_word_break_is_a_fact_without_a_rule_match`, `registered_variation_pair_passes_and_an_unregistered_selector_matches`, `invisibles_respect_complete_emoji_and_joining_context`, `joiner_contexts_match_unicode_data`, `a_non_joiner_beside_a_space_punctuation_or_text_end_is_paste_debris`, `documented_indic_joiners_pass_and_their_near_misses_are_refused`, `a_mongolian_vowel_separator_before_a_final_vowel_passes`, `paste_debris_and_invisibles_preserve_se_asian_zwsp_only_between_valid_neighbors` |
| tag-runs | matches only | `rule/tag-payloads@1`, `exempt/invisibles@1/emoji-sequence` | `complete_flag_contexts_and_every_other_tag_payload`, `arbitrary_text_without_tag_payload_passes_hidden_content`. Flag tag sequences are counted; every other payload is a match. |
| braille-blanks | exercised | `rule/blank-substitutes@1` | `braille_blanks_pass_beside_braille_and_refuse_elsewhere` |
| emoji-sequences | matches only | `rule/emoji@1`, `exempt/invisibles@1/emoji-sequence` | `invisibles_respect_complete_emoji_and_joining_context`. Registered sequences are matched, not yet enumerated as a registry. |
| letter-neighbours | exercised | `rule/apostrophe-variants@1` | `apostrophe_variants_repairs_an_accent_only_between_two_letters`. The nearest scalar before the accent that is not a combining mark, and the scalar directly after it, are letters. |
| nfc-segments | exercised | `rule/non-nfc@1` | `whole_and_segmented_nfc_follow_all_five_corpus_columns`, `nfc_can_create_or_remove_an_invisibles_match` |
| mark-attachment | exercised | `rule/detached-marks@1` | `detached_marks_uses_scalar_stream_handles_myanmar_keycaps_and_resolves_prose_idempotence` |
| mark-runs | exercised | `rule/excessive-marks@1` | `an_excessive_mark_run_is_one_occurrence`, `excessive_marks_refuses_seventh_nfd_mark_with_attribution_and_budget_monotonicity`. One occurrence per run, however far it exceeds six marks; the run length is not yet a fact. |
| ogham-cjk-spacing | matches only | `rule/nonstandard-separators@1`, `rule/ideographic-space@1` | `nonstandard_separators_checks_ogham_contexts`, `ideographic_space_checks_cjk_contexts_with_script_extensions`. An ideographic space beside CJK text passes without a fact. |
| mixed-script-words | exercised | `rule/mixed-script-words@1` | `a_mixed_script_word_is_one_occurrence_over_the_word`, `mixed_script_checks_letter_and_mark_words`. A word is a run of letters and marks that also ends at tatweel after a cursive letter and where a script written without spaces between words meets another script, unless its letters sit between letters of one other script. |
| pack-spellings | exercised | `repertoire/latin-text@1`, `repertoire/greek-text@1`, `repertoire/cyrillic-text@1`, `repertoire/east-asian-text@1` | `generated_spellings_agree_with_pinned_inputs`, `canonical_spellings_require_admitted_source_scalars` |
| grapheme-boundaries | deferred |  | a grapheme-cluster count and length facts |
| decimal-runs | deferred |  | decimal digit sets and a mixed-decimal-run signal |
| sequence-registries | deferred |  | enumeration of every registered emoji, variation, IVD and flag tag sequence |
| compatibility-lookalikes | deferred |  | NFKC changes and decomposition types |
| implicit-bidi | deferred |  | the bidi algorithm with declared paragraph direction |
| confusables | deferred |  | confusables.txt and a reference value to compare against |
<!-- END TABLE: coverage-mechanisms -->

## Deferred

These predicates cannot be inspected yet. Each needs the input or capability shown, and none changes this edition. The [incidence report](../../docs/evidence/corpus/incidence.md#project-fixtures) shows four of them passing every rule in altered fixtures.

<!-- BEGIN TABLE: coverage-deferred -->
| Predicate | Needs | Why |
| --- | --- | --- |
| `prop/Deprecated@1` | a Deprecated table in bounded-unicode (PropList.txt is pinned) | Candidate opt-in rule; some deprecated characters are legitimate historical spellings. |
| `prop/Decomposition_Type@1` | decomposition types and NFKC changes in the inspection tables | Compatibility lookalikes beyond the width forms, such as ligatures and the letterlike symbols, match no rule. |
| `prop/Identifier_Status@1` | IdentifierType.txt in a separately pinned inspection-data supplement | Restricted identifiers are described, not refused. |
| `prop/Bidi_Class@1` | DerivedBidiClass.txt and the bidi algorithm | Implicit reordering without controls needs destination analysis. |
| `prop/Emoji_Presentation@1` | emoji property features from the pinned emoji-data.txt | emoji@1 matches sequences; the emoji properties are not yet reported per scalar. |
| `prop/Numeric_Type@1` | derived numeric properties and decimal digit sets | Needed for a mixed-digit signal such as 1 followed by ARABIC-INDIC DIGIT TWO and 3. |
<!-- END TABLE: coverage-deferred -->
