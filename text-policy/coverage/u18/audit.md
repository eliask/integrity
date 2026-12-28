# Coverage audit for edition u18

Every one of the 1,112,064 Unicode scalar values has exactly one `General_Category`, one raw `Script` and a nonempty `Script_Extensions` set. Every population that inspection reports now has a reviewed disposition, which the gate re-checks against the engine on each commit. The gaps that remain are listed under [Deferred](#deferred). Fullwidth lookalikes, mixed digit sets and a Braille blank inside a word pass every preset today.

## How the audit works

`text-inspect facts --inventory` inspects every scalar value as a one-scalar text and writes [inventory.json](inventory.json). Each scalar feature gets a population of scalar values with the feature. Each rule, pack and exemption gets its singleton population: the scalars it reports when the scalar is the whole text. For a rule that looks only at the scalar, such as `controls`, that is the rule's whole population. For a contextual rule such as `invisibles` it describes only the scalar on its own, since the same scalar can pass or match next to other text. Each population is stored with its count, its number of ranges and a fingerprint. The fingerprint is the SHA-256 of its range listing, one `START..END` line per range in uppercase hexadecimal.

The gate holds the audit in four ways. The test `committed_inventory_is_reproducible` regenerates the inventory and compares it byte for byte. `category_script_and_extension_counts_match_the_ucd_files` recounts categories, scripts and script extensions from the pinned UCD files with its own parser. The catalogue checker recomputes each relation in [dispositions.toml](../dispositions.toml) from the inventory. It also fails when a population or catalogue rule lacks a disposition, when a cited test is missing, or when a deferred predicate becomes inspectable. [Inventory test](../../tests/coverage_inventory.rs) · [Catalogue checker](../../../scripts/check-policy-catalogue.py)

To list a population's ranges, pass its ID: `text-inspect facts --ranges prop/gc/Cf`. After a Unicode or definition change, regenerate the inventory, review its diff and run the checker with `--write` to update the tables below.

```sh
cargo run --release --locked -p text-policy --bin text-inspect -- facts --inventory \
  > text-policy/coverage/u18/inventory.json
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
| `class/Control` | Cc | 65 | `prop/gc/Cc` |
| `class/Format` | Cf | 170 | `prop/gc/Cf` |
| `class/WhiteSpace` | White_Space | 25 | `prop/White_Space` |
| `class/BidiControl` | Bidi_Control | 12 | `prop/Bidi_Control` |
| `class/JoinControl` | Join_Control | 2 | `prop/Join_Control` |
| `class/VariationSelector` | Variation_Selector | 260 | `prop/Variation_Selector` |
| `class/DefaultIgnorable` | Default_Ignorable_Code_Point | 4,174 | `prop/Default_Ignorable_Code_Point` |
| `class/TagPayload` | Tag_Payload | 95 | `scalar/tag-payload` |
| `class/LanguageTag` | Language_Tag | 1 | `scalar/language-tag` |
| `class/CancelTag` | Cancel_Tag | 1 | `scalar/cancel-tag` |
| `class/PrivateUse` | Co | 137,468 | `prop/gc/Co` |
| `class/Noncharacter` | Noncharacter_Code_Point | 66 | `prop/Noncharacter_Code_Point` |
| `class/Unassigned` | Cn | 801,657 | none |
<!-- END TABLE: coverage-classes -->

## What each rule matches alone

Rules whose matches depend on neighbours, such as `repeated-spaces`, match nothing alone. The exemptions are empty by definition, because only a neighbour can supply their context. A pack row counts the scalars the pack refuses on their own.

<!-- BEGIN TABLE: coverage-singletons -->
| Feature | Scalars alone | Ranges | Largest categories |
| --- | ---: | ---: | --- |
| `rule/tag-payloads` | 95 | 1 | Cf 95 |
| `rule/emoji` | 1,202 | 79 | So 1,195, Sk 5, Sm 2 |
| `rule/bidi-controls` | 9 | 2 | Cf 9 |
| `rule/direction-marks` | 3 | 2 | Cf 3 |
| `rule/invisibles` | 4,189 | 16 | Cn 3,769, Mn 263, Cf 153, Lo 4 |
| `rule/controls` | 65 | 2 | Cc 65 |
| `rule/controls-except-tab-lf` | 63 | 3 | Cc 63 |
| `rule/controls-except-lf` | 64 | 3 | Cc 64 |
| `rule/styled-alphanumerics` | 2,243 | 126 | So 558, Ll 505, Lu 467, Lm 325 |
| `rule/width-forms` | 225 | 7 | Lo 107, Ll 26, Lu 26, Po 18 |
| `rule/private-use` | 137,468 | 3 | Co 137,468 |
| `rule/unassigned` | 801,723 | 735 | Cn 801,723 |
| `rule/object-replacements` | 1 | 1 | So 1 |
| `rule/non-nfc` | 1,120 | 73 | Lo 1,061, Mn 15, So 13, Ll 10 |
| `rule/cr` | 1 | 1 | Cc 1 |
| `rule/line-breaks` | 7 | 3 | Cc 5, Zl 1, Zp 1 |
| `rule/soft-hyphens` | 1 | 1 | Cf 1 |
| `rule/paste-debris` | 4 | 3 | Cf 4 |
| `rule/space-variants` | 15 | 5 | Zs 15 |
| `rule/hyphen-variants` | 2 | 1 | Pd 2 |
| `rule/nonstandard-separators` | 4 | 3 | Zs 2, Zl 1, Zp 1 |
| `rule/line-end-whitespace` | 17 | 7 | Zs 16, Cc 1 |
| `rule/outer-whitespace` | 19 | 8 | Zs 16, Cc 3 |
| `rule/repeated-spaces` | 0 | 0 |  |
| `rule/detached-marks` | 2,584 | 334 | Mn 2,090, Mc 477, Me 13, Lm 2 |
| `rule/excessive-marks` | 0 | 0 |  |
| `rule/blank` | 4,203 | 26 | Cn 3,769, Mn 263, Cf 138, Zs 17 |
| `rule/blank-substitutes` | 4 | 3 | Lo 2, So 2 |
| `rule/mixed-script-words` | 0 | 0 |  |
| `rule/latin-ligatures` | 7 | 1 | Ll 7 |
| `rule/word-joiners` | 0 | 0 |  |
| `rule/source-controls` | 62 | 4 | Cc 62 |
| `rule/replacement-characters` | 1 | 1 | So 1 |
| `repertoire/arabic-script` | 1,111,795 | 62 | Cn 801,723, Lo 153,241, Co 137,468, So 7,557 |
| `repertoire/cyrillic-text` | 1,111,800 | 41 | Cn 801,723, Lo 153,396, Co 137,468, So 7,557 |
| `repertoire/east-asian-text` | 1,077,129 | 3,043 | Cn 801,723, Co 137,468, Lo 118,667, So 7,555 |
| `repertoire/greek-text` | 1,111,707 | 66 | Cn 801,723, Lo 153,396, Co 137,468, So 7,557 |
| `repertoire/latin-text` | 1,110,657 | 52 | Cn 801,723, Lo 153,377, Co 137,468, So 7,557 |
| `exempt/invisibles/virama-joiner` | 0 | 0 |  |
| `exempt/invisibles/joining-zwnj` | 0 | 0 |  |
| `exempt/invisibles/word-break-zwsp` | 0 | 0 |  |
| `exempt/invisibles/registered-variation` | 0 | 0 |  |
| `exempt/invisibles/emoji-sequence` | 0 | 0 |  |
| `exempt/invisibles/joining-form-zwj` | 0 | 0 |  |
| `exempt/invisibles/jamo-separator` | 0 | 0 |  |
| `exempt/invisibles/reordering-cgj` | 0 | 0 |  |
| `exempt/invisibles/meteg-joiner` | 0 | 0 |  |
| `exempt/invisibles/arabic-ligature-control` | 0 | 0 |  |
| `exempt/invisibles/indic-ligature-control` | 0 | 0 |  |
| `exempt/invisibles/vowel-separator` | 0 | 0 |  |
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
| `prop/gc/Cc` | 65 | rule | `controls` | exact |  |
| `prop/gc/Cc` | 65 | rule | `controls-except-lf` | superset | LF passes. |
| `prop/gc/Cc` | 65 | rule | `controls-except-tab-lf` | superset | TAB and LF pass; CR passes inside CRLF. |
| `prop/gc/Cc` | 65 | rule | `controls-except-tab-lf` | conditional: [crlf](#mechanisms) |  |
| `prop/gc/Cc` | 65 | rule | `source-controls` | superset | TAB and LF pass; CR passes inside CRLF; U+000C passes alone on its line, as it is when it is the whole text. |
| `prop/gc/Cc` | 65 | rule | `source-controls` | conditional: [page-break-line](#mechanisms) |  |
| `prop/gc/Cc` | 65 | rule | `cr` | superset | CR alone or in CRLF. |
| `prop/gc/Cc` | 65 | rule | `line-breaks` | overlap | LF, VT, FF, CR and NEL; CRLF counts once. |
| `prop/gc/Zl` | 1 | rule | `line-breaks` | subset |  |
| `prop/gc/Zl` | 1 | rule | `nonstandard-separators` | subset |  |
| `prop/gc/Zp` | 1 | rule | `nonstandard-separators` | subset |  |
| `prop/gc/Zs` | 17 | rule | `nonstandard-separators` | conditional: [ogham-cjk-spacing](#mechanisms) | U+1680 and U+3000 pass beside Ogham or CJK letters. |
| `prop/gc/Zs` | 17 | rule | `space-variants` | superset | U+0020 and U+1680 are not variants; U+3000 is one only with no CJK text beside it. |
| `prop/gc/Pd` | 27 | rule | `hyphen-variants` | superset | Only U+2010 and U+2011. |
| `prop/White_Space` | 25 | rule | `outer-whitespace` | superset | TAB, LF, CR and Zs except U+1680 OGHAM SPACE MARK; U+000B, U+000C, U+0085, U+1680, U+2028 and U+2029 stay for their own rules. |
| `prop/White_Space` | 25 | rule | `line-end-whitespace` | superset | Horizontal spaces only: TAB and Zs except U+1680 OGHAM SPACE MARK. |
| `prop/White_Space` | 25 | rule | `repeated-spaces` | conditional: [whitespace-runs](#mechanisms) |  |
| `prop/White_Space` | 25 | rule | `blank` | subset | With the rule's listed blank-looking scalars, such as U+2800 and U+3164. |
| `prop/White_Space` | 25 | rule | `blank` | conditional: [whole-field-blank](#mechanisms) |  |
| `prop/Bidi_Control` | 12 | rule | `bidi-controls` | superset | The direction marks U+200E, U+200F and U+061C have their own rule. |
| `prop/Bidi_Control` | 12 | rule | `direction-marks` | superset | The three direction marks; the other Bidi_Control scalars are bidi-controls's. |
| `prop/gc/Cf` | 170 | rule | `invisibles` | overlap | U+00AD has its own rule, soft-hyphens, and the direction marks theirs, direction-marks. |
| `prop/Default_Ignorable_Code_Point` | 4,174 | rule | `invisibles` | overlap | Includes unassigned default-ignorable code points, which unassigned also matches. U+00AD has its own rule, soft-hyphens. |
| `prop/Default_Ignorable_Code_Point` | 4,174 | rule | `invisibles` | conditional: [invisible-contexts](#mechanisms) |  |
| `prop/Join_Control` | 2 | rule | `invisibles` | subset |  |
| `prop/Variation_Selector` | 260 | rule | `invisibles` | subset |  |
| `prop/gc/Cf` | 170 | rule | `soft-hyphens` | superset | Only U+00AD. |
| `prop/gc/Cf` | 170 | rule | `paste-debris` | superset | U+200B, U+200C, U+2060 and U+FEFF. |
| `prop/gc/Cf` | 170 | rule | `paste-debris` | conditional: [invisible-contexts](#mechanisms) | U+200B passes between Southeast Asian letters, the first of a run there. U+200C matches only beside a space, punctuation or an end of the text, with no combining mark directly after it. U+2060 matches outside word-joining context. |
| `exempt/invisibles/*` | 12 populations | described |  | [invisible-contexts](#mechanisms) | Each counts the format characters invisibles passes in one context. Alone, no scalar has that context. |
| `scalar/tag-payload` | 95 | rule | `tag-payloads` | exact |  |
| `scalar/tag-payload` | 95 | rule | `tag-payloads` | conditional: [tag-runs](#mechanisms) |  |
| `scalar/language-tag` | 1 | rule | `invisibles` | subset |  |
| `scalar/cancel-tag` | 1 | rule | `invisibles` | subset |  |
| `prop/gc/Co` | 137,468 | rule | `private-use` | exact |  |
| `prop/gc/Cn` | 801,723 | rule | `unassigned` | exact | Includes the 66 noncharacters. |
| `class/Unassigned` | 801,657 | rule | `unassigned` | subset | Class::Unassigned leaves out the noncharacters that unassigned matches. |
| `prop/Noncharacter_Code_Point` | 66 | rule | `unassigned` | subset |  |
| `prop/gc/So` | 7,561 | rule | `emoji` | overlap |  |
| `rule/emoji` | 1,202 | rule | `emoji` | conditional: [emoji-sequences](#mechanisms) |  |
| `rule/styled-alphanumerics` | 2,243 | rule | `styled-alphanumerics` | exact | Defined by compatibility decomposition tags, the Roman numerals U+2160 to U+217F and the enclosed and punctuated letters and digits U+2474 to U+24B5, U+1F100 to U+1F10A and U+1F110 to U+1F12A; ordinary superscripts in units match. |
| `rule/non-nfc` | 1,120 | rule | `non-nfc` | conditional: [nfc-segments](#mechanisms) |  |
| `prop/gc/Mn` | 2,090 | rule | `detached-marks` | subset |  |
| `prop/gc/Mc` | 477 | rule | `detached-marks` | subset |  |
| `prop/gc/Me` | 13 | rule | `detached-marks` | subset |  |
| `prop/gc/Mn` | 2,090 | rule | `detached-marks` | conditional: [mark-attachment](#mechanisms) |  |
| `prop/gc/Mn` | 2,090 | rule | `excessive-marks` | conditional: [mark-runs](#mechanisms) |  |
| `prop/gc/L*` | 5 populations | rule | `mixed-script-words` | conditional: [mixed-script-words](#mechanisms) |  |
| `repertoire/*` | 5 populations | repertoire |  | [pack-spellings](#mechanisms) | Each singleton population is every scalar the pack refuses on its own; marked spellings are sequences. |
| `prop/gc/L*` | 5 populations | unrestricted |  |  | Letters of every writing system pass an unrestricted repertoire; packs restrict them explicitly. Scope: repertoire:any. |
| `rule/replacement-characters` | 1 | rule | `replacement-characters` | exact | U+FFFD alone. |
| `rule/object-replacements` | 1 | rule | `object-replacements` | exact | U+FFFC alone. |
| `rule/blank-substitutes` | 4 | rule | `blank-substitutes` | conditional: [braille-blanks](#mechanisms) |  |
| `rule/latin-ligatures` | 7 | rule | `latin-ligatures` | exact | U+FB00 through U+FB06, the Latin ligatures of the Alphabetic Presentation Forms block. |
| `rule/word-joiners` | 0 | rule | `word-joiners` | conditional: [invisible-contexts](#mechanisms) | U+2060 between two visible characters; alone it has no neighbours, so paste-debris matches it. |
| `rule/width-forms` | 225 | rule | `width-forms` | exact | The <wide> and <narrow> compatibility forms other than U+3000, which nonstandard-separators judges in context. |
<!-- END TABLE: coverage-dispositions -->

## Mechanisms

A mechanism is a context that decides a match. `exercised` means tests cover it and inspection reports what it passes. `matches only` means rule matches are counted but passing contexts are not yet reported.

<!-- BEGIN TABLE: coverage-mechanisms -->
| Mechanism | Status | Facts | Evidence or need |
| --- | --- | --- | --- |
| crlf | matches only | `rule/cr`, `rule/line-breaks`, `rule/controls-except-tab-lf`, `rule/source-controls` | `worked_ledgers_all_eight_through_real_engine`, `controls_except_lf_refuses_tab_cr_and_all_cc_except_lf`. CRLF counts as one line break. |
| page-break-line | matches only | `rule/source-controls` | `source_controls_pass_a_form_feed_alone_on_its_line`. A U+000C between the start of the text or a line feed and a line feed, a CRLF or the end of the text. |
| whitespace-runs | exercised | `rule/line-end-whitespace`, `rule/outer-whitespace`, `rule/repeated-spaces` | `a_trailing_whitespace_run_counts_once_per_rule`, `line_end_whitespace_matches_every_hard_break_and_field_end` |
| whole-field-blank | exercised | `rule/blank` | `blank_rule_refuses_whitespace_and_enumerated_blank_fields_but_allows_empty_and_nonblank` |
| invisible-contexts | exercised | `exempt/invisibles/virama-joiner`, `exempt/invisibles/joining-zwnj`, `exempt/invisibles/word-break-zwsp`, `exempt/invisibles/registered-variation`, `exempt/invisibles/emoji-sequence`, `exempt/invisibles/jamo-separator`, `exempt/invisibles/reordering-cgj`, `exempt/invisibles/meteg-joiner`, `exempt/invisibles/arabic-ligature-control`, `exempt/invisibles/indic-ligature-control`, `exempt/invisibles/vowel-separator` | `every_case_has_its_reviewed_outcome`, `joiners_in_their_contexts_are_counted_by_exemption`, `zero_width_space_in_thai_word_break_is_a_fact_without_a_rule_match`, `registered_variation_pair_passes_and_an_unregistered_selector_matches`, `invisibles_respect_complete_emoji_and_joining_context`, `joiner_contexts_match_unicode_data`, `a_non_joiner_beside_a_space_punctuation_or_text_end_is_paste_debris`, `documented_indic_joiners_pass_and_their_near_misses_are_refused`, `a_mongolian_vowel_separator_before_a_final_vowel_passes`, `paste_debris_and_invisibles_preserve_se_asian_zwsp_only_between_valid_neighbors` |
| tag-runs | matches only | `rule/tag-payloads`, `exempt/invisibles/emoji-sequence` | `complete_flag_contexts_and_every_other_tag_payload`, `arbitrary_text_without_tag_payload_passes_hidden_content`. Flag tag sequences are counted; every other payload is a match. |
| braille-blanks | exercised | `rule/blank-substitutes` | `braille_blanks_pass_beside_braille_and_refuse_elsewhere` |
| emoji-sequences | matches only | `rule/emoji`, `exempt/invisibles/emoji-sequence` | `invisibles_respect_complete_emoji_and_joining_context`. Registered sequences are matched, not yet enumerated as a registry. |
| nfc-segments | exercised | `rule/non-nfc` | `whole_and_segmented_nfc_follow_all_five_corpus_columns`, `nfc_can_create_or_remove_an_invisibles_match` |
| mark-attachment | exercised | `rule/detached-marks` | `detached_marks_uses_scalar_stream_handles_myanmar_keycaps_and_resolves_prose_idempotence` |
| mark-runs | exercised | `rule/excessive-marks` | `an_excessive_mark_run_is_one_occurrence`, `excessive_marks_refuses_seventh_nfd_mark_with_attribution_and_budget_monotonicity`. One occurrence per run, however far it exceeds six marks; the run length is not yet a fact. |
| ogham-cjk-spacing | matches only | `rule/nonstandard-separators` | `nonstandard_separators_checks_ogham_and_cjk_contexts_with_script_extensions`. An ideographic space beside CJK text passes without a fact. |
| mixed-script-words | exercised | `rule/mixed-script-words` | `a_mixed_script_word_is_one_occurrence_over_the_word`, `mixed_script_checks_letter_and_mark_words`. A word is a run of letters and marks that also ends at tatweel after a cursive letter and where a script written without spaces between words meets another script, unless its letters sit between letters of one other script. |
| pack-spellings | exercised | `repertoire/latin-text`, `repertoire/greek-text`, `repertoire/cyrillic-text`, `repertoire/east-asian-text` | `generated_spellings_agree_with_pinned_inputs`, `canonical_spellings_require_admitted_source_scalars` |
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
| `prop/Deprecated` | a Deprecated table in bounded-unicode (PropList.txt is pinned) | Candidate opt-in rule; some deprecated characters are legitimate historical spellings. |
| `prop/Decomposition_Type` | decomposition types and NFKC changes in the inspection tables | Compatibility lookalikes beyond the width forms, such as ligatures and the letterlike symbols, match no rule. |
| `prop/Identifier_Status` | IdentifierType.txt in a separately pinned inspection-data supplement | Restricted identifiers are described, not refused. |
| `prop/Bidi_Class` | DerivedBidiClass.txt and the bidi algorithm | Implicit reordering without controls needs destination analysis. |
| `prop/Emoji_Presentation` | emoji property features from the pinned emoji-data.txt | emoji matches sequences; the emoji properties are not yet reported per scalar. |
| `prop/Numeric_Type` | derived numeric properties and decimal digit sets | Needed for a mixed-digit signal such as 1 followed by ARABIC-INDIC DIGIT TWO and 3. |
<!-- END TABLE: coverage-deferred -->
