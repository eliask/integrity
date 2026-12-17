# Field profiles and rules

Choose a configuration for the field you’re adding.

| Field | Configuration |
| --- | --- |
| Multiline body text such as comments, posts and descriptions | `prose@1` with `Repertoire::unrestricted()` or writing-system packs. |
| One-line titles, tags and labels | `label@1` with `Repertoire::unrestricted()` or writing-system packs. |
| A display name | `label@1` with `Repertoire::unrestricted()`. |
| Anything else | `PolicyBuilder::new(edition)` with the rules the field needs. |

Use a separate identifier policy such as PRECIS or UTS #39 for account identifiers, and inspect legal name records without repairs to preserve their exact spelling.

On refusal, show the user which character or span of text was refused and where it appears, and keep the rule ID in diagnostics. [Writing-system packs](#writing-system-packs) · [Rust API](design.md) · [Inspector commands](inspector.md#choose-an-operation)

## Field profiles

Build a field's policy with `PolicyBuilder::new(edition).preset(PresetId::PROSE_V1).repertoire(Repertoire::unrestricted()).build()`, or pass `Repertoire::packs(PackId::LATIN_V1.into())` or another pack union as the repertoire. A preset fills the rule map with its rules and actions, which the table below lists. `action(rule, Action::Reject)` or `Action::Repair` then changes one rule, and `Action::Permit` removes it. To cap or require length, use `limit(Unit::Graphemes, LimitBounds { min: None, max: Some(80) })`. `Policy::into_builder()` gives a builder holding the policy's settings. The policy keeps no record of its preset: the inspector and debugger label a policy `prose@1` or `label@1` when its rule map is exactly that preset's, whatever its repertoire and limits, and `Custom` otherwise. [Presets](../spec/policy-string-1.md#presets)

`prose@1` assumes each line feed (LF) produces a line break and spacing within lines and at the start is visible. `label@1` assumes compact single-line rendering that trims edges and displays one space between words. Choose a profile for the renderer that displays the field. [Hidden channels in whitespace](#hidden-channels-in-whitespace)

<!-- BEGIN TABLE: field-rules -->
| Rule | Action | What it stops |
| --- | --- | --- |
| `cr@1` | Repairs | Windows and old Mac line endings (CRLF and CR), which make the same text compare differently from text with plain line feeds. Repair converts each to a line feed (LF). |
| `paste-debris@1` | Repairs | Soft hyphens, word joiners, byte-order marks and zero-width spaces that copying leaves inside text, where they split words for search and matching, and zero-width non-joiners beside a space or punctuation, where they do nothing. Zero-width spaces that separate Thai, Khmer, Lao or Myanmar words pass. Repair removes them. |
| `space-variants@1` | Repairs | Look-alike spaces such as the no-break space, which give the same visible text another spelling. Repair replaces each with an ordinary space. |
| `hyphen-variants@1` | Repairs | Look-alike hyphens, such as the non-breaking hyphen in some pasted phone numbers, which give the same visible text another spelling. Repair replaces each with an ordinary hyphen (-). |
| `non-nfc@1` | Repairs | Accented letters spelled as a letter plus a separate accent, which look the same as the one-character spelling but compare as different text. Repair rewrites each in its composed form (NFC). |
| `repertoire@1` | Refuses | Characters outside the packs you chose, such as symbols, emoji and other writing systems. |
| `bidi-controls@1` | Refuses | Direction controls that reorder what is shown, so a name ending in .exe can appear to end in .png. |
| `invisibles@1` | Refuses | Invisible formatting characters that can hide data or split a word so a filter misses it. Joiners that emoji and some scripts need still pass. |
| `controls-except-lf@1` | Refuses | Control characters such as tab, escape or Ctrl+C, which terminals and programs can treat as commands. Line feeds pass. |
| `tag-payloads@1` | Refuses | Hidden text written in invisible tag characters, which software reads but people cannot see. Flags such as Scotland's, built from these characters, still pass. |
| `private-use@1` | Refuses | Characters whose look depends on a particular font or app, so readers elsewhere see something else. |
| `unassigned@1` | Refuses | Character codes Unicode has not assigned or has reserved, which have no defined meaning as text. |
| `nonstandard-separators@1` | Refuses | Unusual separators, such as the Unicode line and paragraph separators or a wide ideographic space between non-CJK words, which programs show inconsistently and which can carry hidden data. |
| `detached-marks@1` | Refuses | Accents and other combining marks with no letter to attach to, which can stack onto neighboring text or show as stray symbols. |
| `excessive-marks@1` | Refuses | Stacks of seven or more marks on one letter, which can spill over neighboring lines. |
| `blank@1` | Refuses, labels only | Text made only of spaces or blank-looking characters, which looks empty but counts as filled in. Empty text does not match. |
| `line-end-whitespace@1` | Repairs, prose only | Spaces or tabs at line ends, which the display hides and which can carry hidden data. Repair trims them. |
| `outer-whitespace@1` | Repairs, labels only | Spaces and line breaks around a label, which the display discards and which can carry hidden data. Repair trims them. |
| `line-breaks@1` | Refuses, labels only | Line breaks, which a one-line label cannot show and which can make one entry look like several. |
| `repeated-spaces@1` | Refuses, labels only | Runs of two or more spaces inside a label, which display as one space and can carry hidden data. |
| `styled-alphanumerics@1` | Refuses, labels only | Letters and digits in encoded styles, such as bold A or circled 1, which filters can miss and screen readers read poorly. |
| `mixed-script-words@1` | Refuses, labels only | Words that mix writing systems to pass as another word, such as paypal with a Cyrillic a. |
<!-- END TABLE: field-rules -->

`prose@1` permits styled letters and digits, which are ordinary in maths and units such as m² and ℝ, and words that mix writing systems, which matched 1 of 7,976 edited sentences in eight languages. `label@1` refuses both, because display names are a spoofing target. Add either rule to a prose field that needs it, with `action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)` on the builder or in a short form such as `prose@1:any:mixed-script-words@1=reject`. The result is labelled `Custom`. [What fields decide in multilingual text](evidence/corpus/incidence.md#what-fields-decide)

## Writing-system packs

`repertoire@1` rejects text outside the union of the selected packs. Each pack is a selector: it picks letters and spellings from the edition's Unicode data and applies its own exclusions and additions. Its membership follows the edition, so a Unicode upgrade arrives as a new edition under the same pack ID, while a change to the selector or its lists gets a new pack ID. [What an ID promises](#what-an-id-promises) Pass `Repertoire::packs(PackSet::new([PackId::LATIN_V1, PackId::GREEK_LIMITED_V1])?)` to the builder's `repertoire`. Repeating a pack has no effect. `policy.repertoire()` reports the selected repertoire (`PackSet` or unrestricted). The guard checks after enumerated repairs and before NFC, then the candidate must pass the same rule.

`latin@1` uses the precomposed-canonical spelling model; callers needing multi-scalar Latin orthographies (such as Yoruba, Navajo, Guarani, or Lithuanian) should select `Repertoire::unrestricted()`.

`PackSet::EUROPEAN_LIMITED` selects Latin, Greek and Cyrillic. `PackSet::MULTILINGUAL_LIMITED` also selects CJK. `label@1` applies the mixed-script word rule alongside either; add the rule to `prose@1` to do the same there.

| Shared by every pack | Reason |
| --- | --- |
| ASCII space and digits | Ordinary word spacing and decimal numbers. |
| ASCII punctuation and symbols | Basic punctuation, operators and literal syntax. |
| LF | One spelling for a multiline break. |
| Curly quotes `‘ ’ ‚ “ ” „` and guillemets `« » ‹ ›` | Quotation and apostrophe conventions across languages. |
| En and em dash and ellipsis `…` | Ranges, interruptions and omitted text. |
| Inverted `¿ ¡` | Opening marks in Spanish. |
| `€ £ ° § ·` | Currency, degrees, section references and middle-dot orthography. |

TAB is outside the shared set because HTML collapses it like a space. CR is outside the shared set because `cr@1` repairs CRLF and lone CR to LF. Other digits, emoji and additional Common symbols are candidates for later packs. [Hidden channels in whitespace](#hidden-channels-in-whitespace)

| Additional members of `latin@1` | Reason |
| --- | --- |
| Unicode letters (`L*`) with primary script Latin | Covers Latin orthographies while keeping Common and Inherited closed by default. |
| Shared `Latn` `Script_Extensions` (`Identifier_Status=Allowed`) and Hawaiian ʻokina (`U+02BB`) | Adds exactly two scalars in Unicode 18.0.0: `U+02BC` (the only `Identifier_Status=Allowed` Common/Inherited letter with `Latn` in `Script_Extensions`; `U+02C7`, `U+02C9`, `U+02CA`, `U+02CB`, and `U+02CD` are `Restricted`) and `U+02BB`. |
| Ordinals `ª º` | Keep the letters used in conventional ordinal abbreviations. |
| Ordinary compatibility letters such as Dutch `Ĳ` | Preserve orthographic letters with established uses. |

All packs exclude default ignorables, letters that change under NFC, and letters tagged `<font>`, `<super>`, `<sub>`, `<circle>`, `<square>`, `<wide>` or `<narrow>`, with the Latin ordinal exceptions above. [UnicodeData.txt](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) · [Scripts.txt](../../bounded-unicode/tools/ucd-18.0.0/Scripts.txt) · [DerivedCoreProperties.txt](../../bounded-unicode/tools/ucd-18.0.0/DerivedCoreProperties.txt) · [DerivedNormalizationProps.txt](../../bounded-unicode/tools/ucd-18.0.0/DerivedNormalizationProps.txt)

`greek-limited@1` covers Greek, `cyrillic-limited@1` covers Cyrillic, and `cjk-limited@1` covers Han, Hiragana, Katakana and Hangul. Each selects letters (`L*`) by primary script, or by `Script_Extensions` for Common and Inherited letters. Bopomofo is reserved for a later pack revision.

The default for limited packs requires UTS #39 `Identifier_Status=Allowed` along with the exclusions above. This admits `々` in `佐々木` and `〆` in `〆切`. It excludes obsolete letters such as polytonic Greek `ἀ` and forms classified as `Not_NFKC` such as Greek `ϐ`, kana digraph `ゟ` and archaic Hangul `ㅥ`. [UTS #39 18.0.0 identifier profile](https://www.unicode.org/reports/tr39/tr39-34.html#General_Security_Profile) · [IdentifierStatus.txt](../../bounded-unicode/tools/ucd-18.0.0/IdentifierStatus.txt)

For Han-script characters outside the unified ideographs, `cjk-limited@1` also admits letter numbers (`Nl`) marked `Allowed`, subject to the same exclusions. In the pinned data, this admits only `〇` (U+3007), as in `二〇二六年`. All 12 Hangzhou numerals are `Restricted`. [UnicodeData.txt](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) · [IdentifierStatus.txt](../../bounded-unicode/tools/ucd-18.0.0/IdentifierStatus.txt)

For unified ideographs, `cjk-limited@1` admits letters marked `Allowed` or listed in `kUnihanCore2020` or `kJIS0213`, subject to the same exclusions. Core 2020 covers common-use ideographs such as `㶲` in `㶲分析` and `𠮟` in `𠮟る`. The JIS X 0213 mapping adds characters such as `﨑` in `山﨑`. Unicode classifies U+FA11 as unified and it has no canonical decomposition. The NFC rule excludes compatibility ideographs whose canonical decomposition is a single unified ideograph. [Unicode 18.0.0 Han repertoire](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-18/) · [PropList.txt](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt) · [Unihan_Selected.txt](../../bounded-unicode/tools/ucd-18.0.0/Unihan_Selected.txt)

`cjk-limited@1` refuses `𠮷` (U+20BB7), so it refuses the surname `𠮷田`. `𠮷` is a variant of `吉` that Japan's family register accepts in names, and it is on none of the three lists above. A user whose name is written this way cannot correct it, so leave out packs for display names. If a pack refuses a character, show it to the user. The refusal reports it as `FindingKind::OutsideRepertoire { scalar }`, with its original attribution in `refused.attribution()`. [MJ032129 family-register entry](https://moji.or.jp/mojikibansearch/info?MJ%E6%96%87%E5%AD%97%E5%9B%B3%E5%BD%A2%E5%90%8D=MJ032129)

The limited packs also admit these letters required by modern orthographies, together with their NFD spellings. [Pinned Unicode categories and decompositions](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt)

- Bulgarian `ѝ` and `Ѝ` (U+045D and U+040D, NFD `и\u{0300}` and `И\u{0300}`). The grave accent distinguishes the pronoun `ѝ` “her” from the conjunction `и` “and”. [Institute for Bulgarian Language](https://ibl.bas.bg/pishi_pravilno/bukva-i-s-udarenie-v-balgarskiya-ezik/)
- Macedonian `ѐ` and `Ѐ` (U+0450 and U+0400, NFD `е\u{0300}` and `Е\u{0300}`). The grave accent distinguishes forms such as `сѐ` “everything” and `се` “oneself”. [Macedonian orthography, 2nd edition, §325](https://pravopis.mk/sites/default/files/Pravopis-2017.PDF)
- Modern standalone Hangul letters U+3131–U+3163 for letter names, shapes such as `ㄱ자`, grammar descriptions such as `ㄷ 불규칙 활용`, and informal expressions such as `ㅋㅋㅋ`. [Korean orthography, 2017](https://www.law.go.kr/%ED%96%89%EC%A0%95%EA%B7%9C%EC%B9%99/%ED%95%9C%EA%B8%80%EB%A7%9E%EC%B6%A4%EB%B2%95/%282017-12%2C20170328%29) · [Unicode 18.0.0 Hangul Compatibility Jamo chart](https://www.unicode.org/Public/18.0.0/charts/PDF/U3130.pdf)
- Chinese `鿔` (112), `鿭` (113), `𫟷` (116), `鿬` (117), and `鿫` (118). These standardized element names fall outside all three Han sources above. [Chinese Chemical Society periodic table](https://www.chemsoc.org.cn/a2613.html) · [Taiwan's National Academy for Educational Research element names](https://data.gov.tw/en/datasets/14843) · [2017 encoding proposal](https://www.unicode.org/L2/L2017/17156r-wg2n4830-chem-term.pdf)

`cjk-limited@1` also admits `、 。 「 」 『 』 【 】 ・ 〜` and full-width `！ ？ （ ） ， ： ；`. It admits U+3000 IDEOGRAPHIC SPACE beside a CJK pack letter or one of these punctuation marks. [Hidden channels in whitespace](#hidden-channels-in-whitespace)

In every pack, a grapheme spelling of a letter must have the same canonical decomposition (NFD) as an admitted letter in that pack. Each source scalar must also be admitted by the same pack. Admitted scalars are the pack's letters, listed punctuation and shared characters, and combining marks that occur in the NFD of its letters. This allows reordered marks such as `α\u{0345}\u{0301}` and partial compositions such as `ϊ\u{0301}`. NFC yields `ᾴ` and `ΐ` respectively. Because pack membership requires equivalence to a single precomposed scalar in the pack, multi-scalar Latin orthographies with no single precomposed NFC scalar — such as Yoruba `ẹ́` (`U+1EB9 U+0301`), `ọ́` (`U+1ECD U+0301`), `m̄` (`U+006D U+0304`), and `n̄` (`U+006E U+0304`) — are outside `latin@1` and require `Repertoire::unrestricted()`. The OHM, ANGSTROM and KELVIN signs (U+2126, U+212B and U+212A) and GREEK QUESTION MARK (U+037E) are outside the admitted scalars.

The combining marks U+0340, U+0341 and U+0343 have canonical singleton decompositions. U+0344 decomposes canonically to U+0308 followed by U+0301. All four are outside the admitted scalars and never occur in NFC text. [UnicodeData.txt](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) · [Unicode normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

Hangul admits the conjoining jamo that spell an admitted syllable, including a partially composed syllable followed by its trailing-consonant jamo. An invalid stack is reported over the base and its entire mark run. A detached run is refused at the first mark and reported over the marks when the full range is available. An outside scalar is reported at its own byte range.

### Mixed-script words

`mixed-script-words@1` protects multi-pack fields against lookalike letters from different scripts in one word. It rejects `pаypal` with Cyrillic `а` and reports the entire word. A word is a maximal run of Unicode letters and marks. An intersection of the letters’ `Script_Extensions` passes if it contains a script after ignoring Common and Inherited. A word also passes if every letter with a concrete script can use a script from the same UTS #39 Highly Restrictive combination. The combinations are Latin + Han + Hiragana + Katakana, Latin + Han + Bopomofo, and Latin + Han + Hangul. This allows `Tシャツ`, `iPhone用` and `K팝`. `label@1` selects the rule; add it explicitly to `prose@1` and custom profiles where a lookalike word would deceive readers. [UTS #39 18.0.0 restriction levels](https://www.unicode.org/reports/tr39/tr39-34.html#Restriction_Level_Detection)

A word also ends where a script written without spaces between words meets another script, so Thai with a Latin abbreviation, as in `ต้องwfhรับ`, and Chinese `α粒子` pass. These scripts are the ones most of whose letters have `Line_Break` SA, ID or CJ, such as Thai, Lao, Khmer, Myanmar, Han, Hiragana, Katakana and Yi. A run of such letters with letters of one script written with spaces directly on both sides is inserted into that script's word, not a boundary, so `g\u{101D}ogle` with U+101D MYANMAR LETTER WA is refused. So is an ordinary Thai word written between Latin words without spaces, as in `Facebookและline`. Between two scripts that the combinations above name, such as Hangul and Katakana, the combinations still decide, so `한カ` is refused. A word also ends at a letter of `Joining_Type` Join_Causing, such as U+0640 ARABIC TATWEEL, after a letter of a cursive script, so the Arabic prefix `لـ` can come before a name in any script. After any other letter it stays inside the word, so `p\u{0640}\u{0430}\u{0640}ypal` is refused. A Persian word whose final YEH is a Latin `i` is still one word and refused. [Line-break classes](../../bounded-unicode/tools/ucd-18.0.0/LineBreak.txt) · [Unicode joining types](../../bounded-unicode/tools/ucd-18.0.0/DerivedJoiningType.txt)

The rule does not catch a Thai, Lao, Khmer or Myanmar lookalike at the very start or end of a Latin word, such as `\u{101D}racle` for `oracle` or `hell\u{101D}` for `hello`, because there the script change is a word boundary. Only writing-system packs close this gap today, by refusing those scripts in a Latin field; UTS #39 confusable data could close it later.

## First-principles rules

Choose one action per rule. Repeating the same action has no effect, and overlapping rules can each report a finding. Use `min_limit(unit, min)` and `max_limit(unit, max)` to set length bounds. Build errors identify missing repertoire selections, rules without repairs and out-of-range or inverted limits. [`build` in policy.rs](../src/policy.rs)

After bounding the input, the profile runs selected repairs in order from `cr@1` through `paste-debris@1`, `space-variants@1`, `hyphen-variants@1`, `line-end-whitespace@1` and `outer-whitespace@1`. This handles line endings and paste variants before line-end and outer trimming. The candidate guard then evaluates every rejected rule and the selected repertoire on that post-repair candidate before NFC; raw pre-repair input has no separate rule guard. In particular, `controls-except-lf@1` checks the post-repair candidate (so `label@1` `outer-whitespace@1` trims edge TAB before `controls-except-lf@1` runs, while interior TAB is refused) and `blank@1` evaluates the post-repair candidate (so `"   "` trimmed to `""` passes `blank@1` and is enforced via `min_limit`). The output after NFC must pass every rule. [Pipeline and result](design.md)

At each check, the first matching rule in the table supplies the deciding finding. Control, invisible and line-break rules precede the paste rules. Paste character matches take precedence over layout so a specific character can explain the refusal. Line-end whitespace comes before outer whitespace so a trailing run is identified by its line position. Both come before repeated spaces so a run to trim is identified first. Repertoire follows these rules and precedes mixed-script words so a refused character or mark sequence can explain the refusal before a whole word is flagged.

CLDR is Unicode's Common Locale Data Repository. Its region and subdivision codes validate flag tag sequences.

<!-- BEGIN TABLE: first-principles-rules -->
| Rule | Matches | Repair | Data |
| --- | --- | --- | --- |
| `tag-payloads@1` | Runs of Unicode tag scalars (U+E0020..=U+E007E) outside valid RGI flag tag sequences and BCP-47 language tag markers |  | Unicode 18.0.0, Emoji 18.0, CLDR 49 |
| `emoji@1` | Emoji sequences and emoji presentation scalars outside registered text-presentation pairs |  | Unicode 18.0.0, Emoji 18.0, CLDR 49 |
| `bidi-controls@1` | Unicode bidirectional formatting controls (Bidi_Control) that reorder displayed text |  | Unicode 18.0.0 |
| `invisibles@1` | Format (Cf) and Default_Ignorable_Code_Point characters outside allowed emoji, registered variation, joining, and Southeast Asian word-break contexts |  | Unicode 18.0.0, Emoji 18.0, CLDR 49 |
| `controls@1` | All Unicode control scalars (General_Category=Cc), including tab, LF, and CR |  | Unicode 18.0.0 |
| `controls-except-tab-lf@1` | Unicode control scalars (Cc) other than horizontal tab (U+0009), LF (U+000A), and CR paired in CRLF |  | Unicode 18.0.0 |
| `controls-except-lf@1` | Unicode control scalars (Cc) other than line feed (U+000A), including tab and Ctrl+C |  | Unicode 18.0.0 |
| `styled-alphanumerics@1` | Letters and digits with compatibility tags <font>, <super>, <sub>, <circle>, or <square> |  | Unicode 18.0.0 |
| `private-use@1` | Unicode Private_Use scalars (General_Category=Co) |  | Unicode 18.0.0 |
| `unassigned@1` | Unassigned scalars (General_Category=Cn), including Unicode noncharacters |  | Unicode 18.0.0 |
| `non-nfc@1` | Text segments that differ from their Unicode Normalization Form C (NFC) spelling | Rewrites each in its composed form (NFC) | Unicode 18.0.0 |
| `cr@1` | Carriage return (U+000D) alone or paired with line feed as CRLF | Converts each to a line feed (LF) | Fixed scalar set |
| `line-breaks@1` | Hard line-break sequences (CRLF, LF, VT, FF, CR, U+0085 NEL, U+2028 LS, U+2029 PS) |  | Fixed scalar set |
| `paste-debris@1` | Soft hyphens (U+00AD), word joiners (U+2060), byte-order marks (U+FEFF), zero-width spaces (U+200B) outside Southeast Asian word-break context, and zero-width non-joiners (U+200C) beside a space, punctuation or an end of the text | Removes them | Unicode 18.0.0 |
| `space-variants@1` | Non-breaking and typographical width spaces (U+00A0, U+2000..=U+200A, U+202F, U+205F) | Replaces each with an ordinary space | Fixed scalar set |
| `hyphen-variants@1` | Unambiguous hyphen variants U+2010 HYPHEN and U+2011 NON-BREAKING HYPHEN | Replaces each with an ordinary hyphen (-) | Fixed scalar set |
| `nonstandard-separators@1` | U+2028/U+2029, Ogham U+1680 outside Ogham letter context, and ideographic space U+3000 outside contiguous runs adjacent to CJK letters, listed punctuation, or U+3007 |  | Unicode 18.0.0 |
| `line-end-whitespace@1` | Horizontal whitespace runs immediately before a hard line break or at field end | Trims them | Unicode 18.0.0 |
| `outer-whitespace@1` | Leading and trailing White_Space runs at the edges of a field | Trims them | Unicode 18.0.0 |
| `repeated-spaces@1` | Runs of two or more consecutive horizontal whitespace characters |  | Unicode 18.0.0 |
| `detached-marks@1` | Combining marks (Mn, Mc, Me) and UAX #29 extenders without an allowed base or complete emoji/variation sequence |  | Unicode 18.0.0, Emoji 18.0 |
| `excessive-marks@1` | Seventh and subsequent consecutive combining marks (Mn, Mc, Me) in NFD within a single mark run |  | Unicode 18.0.0 |
| `blank@1` | Nonempty candidates consisting solely of White_Space or blank format scalars (U+2800, U+3164, U+115F, U+1160, U+FFA0, U+180E, U+034F, U+200B, U+200C, U+200D, U+2060, U+FEFF); empty text does not match |  | Unicode 18.0.0, fixed list |
| `mixed-script-words@1` | Letter-and-mark words combining incompatible writing systems outside UTS #39 Highly Restrictive mixes, where a word also ends at tatweel after a cursive letter and where a script written without spaces between words meets another script, unless its letters sit between letters of one other script |  | Unicode 18.0.0 |
| `repertoire@1` | Scalars and combining sequences outside the selected pack union |  | [Writing-system packs](#writing-system-packs) |
<!-- END TABLE: first-principles-rules -->

## What an ID promises

A rule or pack ID names a definition: an algorithm with its parameters and fixed lists, applied to the edition's Unicode data. The same ID can therefore admit different characters under a later edition, and a result's behaviour is fixed only by its IDs, its edition and the evaluation semantics (`core@1`) together. Pin the edition with the IDs to keep a behaviour; a `tp1:` policy string does both. [Edition manifest](../spec/edition-manifest-1.md) · [Permanence](../spec/policy-string-1.md#permanence) · [Unicode input digests](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS)

| Change | New identity |
| --- | --- |
| Unicode changes a character's properties, such as its Script_Extensions | Edition |
| Unicode revises grapheme segmentation | Edition |
| The emoji registry gains a sequence | Edition |
| A rule changes when it matches, accepts or repairs a character, such as a joiner | Rule ID |
| A selector pack changes its selector, exclusions or additions | Pack ID |
| A list pack gains or loses a character | Pack ID |
| A preset changes its rules or actions | Preset ID. A policy already built keeps its own rule map. |
| Evaluation changes repair-stage semantics | Semantics version |
| The implementation is corrected to meet an existing contract | A defect notice naming the affected builds |

## Hidden tag payloads

Unicode tag characters encode ASCII and usually stay invisible. A payload is a maximal run of U+E0020–U+E007E. `tag-payloads@1` refuses the run at its original byte range except in two contexts.

- A black flag U+1F3F4 immediately followed by the payload and U+E007F CANCEL TAG. Subtract U+E0000 from each payload scalar to get ASCII. The result must be a lowercase subdivision ID such as `usca` or a three-digit region code with CLDR status `regular`, `deprecated` or `macroregion`. The sequence has at most 32 scalars including its base and terminator. [Emoji Annex C](https://www.unicode.org/reports/tr51/tr51-31.html#valid-emoji-tag-sequences)
- U+E0001 LANGUAGE TAG immediately before a payload whose entire ASCII spelling matches `[A-Za-z]{1,8}(-[A-Za-z0-9]{1,8})*`. For example, a legacy tag spelling `ja-JP` can precede Japanese text. [Unicode 18 `23.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

The language and cancellation markers themselves pass. So do controls that affect text direction or join letters, variation selectors that choose a glyph form, and other format characters such as zero-width break hints and byte-order marks. Use inspection when the supplied text is a fragment or deliberately quotes a bare payload. [Directional formatting](https://www.unicode.org/reports/tr9/tr9-52.html#Directional_Formatting_Characters) · [Special characters](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

## Emoji matching

`emoji@1` matches the Unicode repertoire recommended for general interchange (RGI), valid flag tag sequences, registered emoji-presentation pairs, and multi-scalar minimally qualified or unqualified entries in the Emoji 18 test data. Both keycap spellings and standalone skin-tone or hair components from `Basic_Emoji` count. Plain digits, bare © and a lone regional indicator pass. [Emoji definitions](https://www.unicode.org/reports/tr51/tr51-31.html#Definitions) · [Emoji 18 spellings](../../bounded-unicode/tools/ucd-18.0.0/emoji-test.txt)

Matching is bounded by the grapheme cluster, the group of characters Unicode treats as one text unit. A cluster of recognized elements separated by U+200D ZERO WIDTH JOINER can match in full. Otherwise, the check takes the longest match starting at each position and skips both scalars of every registered text-presentation pair ending in U+FE0E. [Presentation pairs](../../bounded-unicode/tools/ucd-18.0.0/emoji-variation-sequences.txt) · [Grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)

`emoji@1` is reject-only (`BuildError::NoRepair(RuleId::EMOJI_V1)` is returned if repair is requested). Matching stops at the first non-emoji scalar in a cluster such as an attached combining mark. [`emoji` in emoji.rs](../src/matchers/emoji.rs)

## Copy-paste repairs and spacing

`paste-debris@1` matches U+00AD SOFT HYPHEN, U+2060 WORD JOINER, U+FEFF ZERO WIDTH NO-BREAK SPACE (also used as a byte-order mark), and U+200B ZERO WIDTH SPACE except when U+200B sits directly between a preceding Southeast Asian (`Thai`, `Khmr`, `Laoo`, `Mymr`) letter or mark and a following letter from those scripts. When checking U+200B neighbors, it skips over unconditionally-deleted U+00AD, U+2060, and U+FEFF scalars on both sides, while not skipping U+200B itself (so `ก\u{00AD}\u{200B}ข` and `ก\u{200B}\u{00AD}ข` preserve U+200B and repair to `ก\u{200B}ข`, whereas `ก\u{200B}\u{200B}ข` deletes both). Soft hyphens carry hyphenation points, zero-width space marks word breaks in Thai, Khmer, Lao, and Myanmar, and word joiner prevents a line break. A pasted byte-order mark can occur at the start of the field.

`paste-debris@1` also matches U+200C ZERO WIDTH NON-JOINER where the nearest character on either side is a space or punctuation, or the text ends, as after the Arabic comma in `،\u{200C} `. It looks past combining marks, further non-joiners and the four characters above, which it deletes in the same pass. There the non-joiner cannot change how letters join, and `invisibles@1` refuses it too. Elsewhere it stays, and `invisibles@1` decides whether it passes. [Invisibles and format characters](#invisibles-and-format-characters)

`space-variants@1` folds each U+00A0, U+2000–U+200A, U+202F and U+205F to U+0020 SPACE. Enable it when the field can give up spacing widths and non-breaking behavior, including the no-break space in `10\u{00A0}000`. U+3000 IDEOGRAPHIC SPACE keeps its full width under this rule.

`hyphen-variants@1` folds each U+2010 HYPHEN and U+2011 NON-BREAKING HYPHEN to `-`. Enable it when the field accepts ASCII hyphens and can give up the non-breaking behavior of U+2011, as in some pasted phone numbers.

Horizontal whitespace is Unicode `White_Space` excluding LF, VT, FF, CR, U+0085, U+2028 and U+2029. It includes tabs and U+3000 IDEOGRAPHIC SPACE. [Unicode 18.0.0 `White_Space`](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt)

`line-end-whitespace@1` matches each horizontal whitespace run immediately before a hard line break or at the end of the field. Repair suits renderers that show each line break as a break and discard the whitespace before it, such as plain text. It preserves leading indentation such as Japanese U+3000 paragraph indents. Normal HTML flow renders a line break as a space and keeps U+3000 and U+00A0, so there repair narrows a visible gap. In CommonMark prose, two or more trailing spaces can create a hard line break. Reject `line-end-whitespace@1` for Markdown fields so the author can decide how to preserve the break. [CommonMark 0.31.2 hard line breaks](https://spec.commonmark.org/0.31.2/#hard-line-breaks)

`outer-whitespace@1` suits single-line labels. It matches leading and trailing runs of Unicode `White_Space`, including U+3000. A field made entirely of whitespace has one match.

`repeated-spaces@1` rejects runs of two or more horizontal whitespace characters, including mixed runs such as `" \u{3000}"`. Enable it for single-spaced fields such as compact labels.

A repair gives `ChangesGraphemeSegmentation` if it changes grapheme boundaries outside the repaired span. This can happen when deleting the zero-width space from `e\u{200B}\u{0301}` or attempting to trim the space with an attached accent in `"a \u{0301}\n"`. Deleting a character that extends the cluster before it, such as U+200C before a space, ends that cluster at the deletion and is not a conflict. The conflict gives the original byte ranges involved, and `RepairConflictCause::SplitsGrapheme` is reserved in the conflict taxonomy for repairs that split a grapheme cluster. [`check_segmentation` in rewrite.rs](../src/profile/rewrite.rs)

### Hidden channels in whitespace

A few-bit bound on hidden choices requires field limits and a profile that rules out spellings the target renderer shows identically. Default HTML collapses tabs and repeated spaces and can render a line break as a space. Use a repertoire that refuses TAB and match the profile to the field's whitespace rendering. `cjk-limited@1` admits U+3000 immediately beside a single CJK pack letter or listed CJK punctuation, while `nonstandard-separators@1` admits contiguous runs of U+3000 adjacent to a CJK script letter (`Hani`, `Hira`, `Kana`, `Hang`, `Bopo`), listed CJK punctuation, or U+3007 (including Japanese paragraph double-indents such as `\u{3000}\u{3000}日`) while refusing U+3000 runs without a CJK neighbor (`"\u{3000}\u{3000}"` or `"  \u{3000}\u{3000}abc"`). This keeps the alternate space spelling from carrying hidden information between Latin words. [CSS white-space processing](https://www.w3.org/TR/2016/WD-CSS22-20160412/text.html#white-space-model)

## Bidirectional controls

`bidi-controls@1` refuses each Unicode `Bidi_Control`, including directional marks, embeddings, overrides and isolates. Arabic and Hebrew letters pass. A renderer can supply isolation around the field. [Unicode property list](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt) · [Directional formatting](https://www.unicode.org/reports/tr9/tr9-52.html#Directional_Formatting_Characters)

## Invisibles and format characters

`invisibles@1` refuses characters in the Unicode format category (`General_Category=Cf`) or with the `Default_Ignorable_Code_Point` property, except in the contexts below. Examples include zero-width space, soft hyphen, byte-order marks and combining grapheme joiner. The format category also covers visible signs such as the Arabic number signs. [Unicode character data](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) · [Derived properties](../../bounded-unicode/tools/ucd-18.0.0/DerivedCoreProperties.txt)

- Listed Emoji 18 spellings, registered emoji variation pairs (`U+FE0F`, such as `U+203C U+FE0F`), registered text-presentation pairs (`U+FE0E`), and valid flag tag sequences must each cover the whole grapheme cluster to qualify. Sanctioned two-scalar non-emoji variation sequences from [StandardizedVariants.txt](../../bounded-unicode/tools/ucd-18.0.0/StandardizedVariants.txt) (such as `U+0030 U+FE00`, `U+2018 U+FE00`, and `U+1820 U+180B`) and [IVD_Sequences.txt](../../bounded-unicode/tools/ucd-18.0.0/IVD_Sequences.txt) (such as `U+3402 U+E0100`) also pass `invisibles@1` and `detached-marks@1` under unrestricted repertoires when the variation selector immediately follows its registered base scalar without intervening marks or chained selectors; restricted packs (`latin@1`, `cjk-limited@1`, and siblings) still admit only pack-defined spellings. The check still refuses bare selectors, unregistered bases, chained selectors, unlisted emoji chains, and legacy language tags. Each refused tag payload has one finding over its full run. [Emoji test data](../../bounded-unicode/tools/ucd-18.0.0/emoji-test.txt) · [Variation pairs](../../bounded-unicode/tools/ucd-18.0.0/emoji-variation-sequences.txt) · [Flag criteria](#hidden-tag-payloads)
- U+200C ZERO WIDTH NON-JOINER (ZWNJ) and U+200D ZERO WIDTH JOINER (ZWJ) pass immediately after a character with `Canonical_Combining_Class=Virama` (9). Virama marks suppress an implicit vowel. ZWNJ also passes between two letters that share a cursive script, whatever their joining types, looking past combining marks such as Arabic vowel marks on either side. A cursive script has a letter of `Joining_Type` Dual, Left or Right, as Arabic, Syriac, N'Ko and Mongolian do. For example, Persian `می\u{200C}خواهم` and the plural `کار\u{200C}ها` pass, although REH never joins the letter after it. ZWNJ inside the Latin `pay\u{200C}pal`, between letters of different scripts, after a digit or inside an emoji or tag sequence is refused. ZWNJ beside a space, punctuation or an end of the text cannot affect shaping and is refused, even after a virama, as other paste debris is; `paste-debris@1` deletes it first when the field repairs that rule. U+200B ZERO WIDTH SPACE passes directly between a preceding Southeast Asian (`Thai`, `Khmr`, `Laoo`, `Mymr`) letter or mark and a following letter from those scripts, skipping U+00AD, U+2060, and U+FEFF on both sides (though those three scalars themselves are still refused unless deleted by `paste-debris@1`). [RFC 5892, Appendix A.1 and A.2](https://www.rfc-editor.org/rfc/rfc5892.html#appendix-A.1) · [Unicode joining types](../../bounded-unicode/tools/ucd-18.0.0/DerivedJoiningType.txt)

Reject `emoji@1` if the field also refuses emoji.

## Control characters

`controls@1` refuses every scalar in Unicode category `Cc`, including TAB, LF, CR, DEL and the C1 controls. Use `controls-except-tab-lf@1` when the field needs tabs and line breaks. It allows TAB and LF, plus CR immediately before LF. A lone CR is refused at its own byte range. [Unicode character data](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt)

Use `cr@1` with `controls-except-tab-lf@1` to require LF line endings. Repairing `cr@1` converts CR and CRLF before the control rule checks the candidate.

## Styled alphanumerics

`styled-alphanumerics@1` refuses a scalar if its Unicode compatibility decomposition has a `<font>`, `<super>`, `<sub>`, `<circle>` or `<square>` tag and contains a letter or decimal digit. Findings give the scalar and tag. This catches spellings such as 𝐀 and ①. Ordinals ª and º, trademark ™ and information sign ℹ are allowed. `label@1` selects it; `prose@1` does not, because mathematics, units and phonetic text use these characters. Add it to prose fields that can give them up. [Unicode character data](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt)

## Private-use and unassigned scalars

`private-use@1` matches private-use scalars (`Co`). `unassigned@1` matches category `Cn`, including reserved noncharacters. Inspection names the two categories and identifies noncharacters separately. [Unicode character data](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) · [Noncharacter property](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt)

## Normalization and lines

NFC gives canonically equivalent spellings the same representation. A `non-nfc@1` finding covers the original segment whose NFC differs. Segments split before a scalar with combining class zero and `NFC_Quick_Check=Yes`. The repair performs canonical decomposition, ordering and composition, including Hangul. Reordering or composing marks can change which character precedes a joiner. The guard and the final check preserve the `invisibles@1` requirement on both spellings. [Unicode normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

`cr@1` reports a CR followed by an LF (CRLF) or a lone CR as one span. The repair replaces each with a single LF. `line-breaks@1` matches CRLF once and also matches LF, vertical tab, form feed, CR, NEXT LINE (U+0085), line separator and paragraph separator. Decide how to join lines in the caller. [Unicode line-break data](../../bounded-unicode/tools/ucd-18.0.0/LineBreak.txt)
