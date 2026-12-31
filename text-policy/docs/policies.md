# Field profiles and rules

A field's policy is a preset's rule map plus a repertoire, length limits and any single-rule changes. Use `prose` for multiline text, where it keeps the author's typography, `label` for single-line names and labels, where it folds that typography into plain spaces and hyphens, and `source` for source code and other files checked as they are stored, where it changes nothing. Store the pinned `tp1:` string the policy gives, never the preset name. [Configuration for each destination](destinations.md) · [Rust API guide](design.md)

## Field profiles

`prose` assumes that each line feed (LF) makes a line break and that whitespace at a line end is disposable. It keeps spacing within lines, tabs included, and the author's choices about where words and numbers may break: no-break and typographic spaces, the hyphens U+2010 and U+2011, soft hyphens, which a browser honours in a narrow column, and word joiners between two characters. `label` assumes compact single-line display that trims the edges and shows one space between words. It replaces the space and hyphen variants with ASCII, writes one space for a tab or a run of spaces, deletes soft hyphens and word joiners, refuses direction marks, which control reading order, and refuses non-empty text that only looks blank; an empty result passes unless the policy sets a minimum length.

`source` checks literal source text: the bytes of a file or a code review as they are stored. It cannot tell an identifier from a string or a comment, so it refuses everything a reviewer cannot see or that changes what is shown, wherever it stands:

- direction controls, which make code read differently from how it compiles, and direction marks anywhere, since a mark at the start of a file can turn its first paragraph around in a viewer;
- invisible characters that no writing system or emoji sequence needs, soft hyphens, word joiners and hidden tag text;
- U+2028 LINE SEPARATOR and U+2029 PARAGRAPH SEPARATOR, which end a line in JavaScript and some editors but not in others, and the Ogham and ideographic spaces outside their own scripts;
- object placeholders (U+FFFC), blank characters that are not spaces (such as U+2800 outside Braille), unassigned code points and noncharacters;
- control characters other than tab and line feed, including a carriage return that no line feed follows, which lets a terminal print one line over another; a form feed that is alone on its line passes, as the page break GNU-style sources and licence texts use.

`source` also reads one encoding signature at the very start of a file's bytes, the byte-order mark that Windows editors often save, as the file's encoding rather than its text (`bom=strip` in its pinned string). The check is of the original file, which keeps its signature; the accepted text, the decoded value a program receives, starts after it. A signature directly before the `#!` that starts a script stays text and is refused, since the system cannot run a script whose first two bytes are not `#!`; save that file without it. A second or interior U+FEFF is an invisible character. Text a program already holds decoded, such as a string, has no signature: a leading U+FEFF there is refused like any other. To check a file's bytes literally, signature included, as for a JSON or CSV consumer that cannot read one, use `source:any:bom=text` (`text-inspect --policy source --bom text`).

Tabs, LF and CRLF line endings, trailing and repeated spaces, typographic spaces and hyphens, decomposed accents, words mixing writing systems, text not in NFC and every writing system pass; the review reports the mixed words, the decomposed spellings and the typographic spaces for a reader to judge. It repairs nothing, normalizes nothing, trims nothing and sets no repertoire or length, so the accepted text is the decoded input. A narrower check refuses only direction controls: `any:direction-overrides=reject,direction-isolates=reject,direction-embeddings=reject`. Because it refuses every unexplained invisible character, it also refuses a zero-width non-joiner beside a space or punctuation, which Persian keyboards leave in ordinary prose, and stray zero-width spaces: 34 of 997 Persian and 7 of 997 Hindi corpus sentences have one. In code an invisible difference at the end of a string literal is a hiding place, so `source` keeps refusing them; check Persian or Hindi prose files in a repository, such as translations and documentation, with `prose`, which removes them.

For text bound for a language model, `source` with the review beside it checks data: user requests, files, retrieved documents and tool results. Instructions the operator writes get the stricter, experimental `instructions` recipe, and the application decides which text is which. [Check text for a language model](recipes.md#check-text-for-a-language-model) `source` refuses direction marks, which right-to-left text can use between words; reviewed localization data gets its own pinned policy, `source:any:direction-marks=permit,soft-hyphens=permit,word-joiners=permit`, in which direction controls stay refused. [Check localization data with direction marks](recipes.md#check-localization-data-with-direction-marks)

The destination decides the rest:

- A CommonMark body permits `line-end-whitespace`, because two spaces before a line feed make a line break there.
- A required name sets a minimum of one grapheme cluster, because `label` trims a blank name to an empty one and `blank` does not match empty text.
- A field that cuts long text, such as an HTML input with `maxlength`, needs a maximum in the unit it counts, checked before the text enters it.

[Configurations and their pinned strings](destinations.md#configurations) · [Destination results](../../destinations/README.md)

### What each preset leaves alone

A preset refuses or repairs only what its rules name. Ordinary typography that looks unusual passes unchanged, because readers expect it; add a rule to a field that must give it up. Every entry is the result of running its example, read as a file's bytes; the review is what plain `text-inspect` says. Invisible characters that writing systems need have a page of their own. [Cases and reviewed outcomes](../tests/fixtures/preset-matrix.txt); [Invisible characters that writing systems need](legitimate-invisibles.md)

<!-- BEGIN GENERATED: preset-matrix -->
- **A Latin ligature, such as U+FB01 for fi**: `\u{FB01}ne`
  - **Presets.** `prose`: Passes. `label`: Repairs to `fine` (`latin-ligatures`). `source`: Passes.
  - **Review.** Notes: compatibility character.
  - **To change it.** `latin-ligatures=reject`; `latin-text` admits them.
- **Curly quotes and apostrophes**: `\u{2018}a\u{2019} it\u{2019}s`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** No rule or pack refuses them: every pack shares them; check in the application.
- **An acute accent (U+00B4) typed for an apostrophe**: `don\u{00B4}t`
  - **Presets.** `prose`: Passes. `label`: Repairs to `don\u{2019}t` (`apostrophe-variants`). `source`: Passes.
  - **Review.** Notes: compatibility character.
  - **To change it.** `apostrophe-variants=repair`; a writing-system pack refuses the accent, and the refusal suggests the repair.
- **En and em dashes**: `1\u{2013}2 \u{2014} a`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** The same as curly quotes.
- **Two spaces in a row**: `a  b`
  - **Presets.** `prose`: Passes. `label`: Removes U+0020 (`repeated-spaces`). `source`: Passes.
  - **Review.** Notes: repeated spaces.
  - **To change it.** `repeated-spaces=reject`.
- **A tab inside a line**: `a\u{0009}b`
  - **Presets.** `prose`: Passes. `label`: Repairs to `a b` (`controls-except-lf`). `source`: Passes.
  - **Review.** Notes: tab.
  - **To change it.** `controls-except-lf=reject` refuses it in any field.
- **A no-break space, as in 10 000**: `10\u{00A0}000`
  - **Presets.** `prose`: Passes. `label`: Repairs to `10 000` (`space-variants`). `source`: Passes.
  - **Review.** Notes: space variant.
  - **To change it.** `space-variants=reject`.
- **An ideographic space between Latin words**: `John\u{3000}Smith`
  - **Presets.** `prose`: Refuses (`ideographic-space`). `label`: Repairs to `John Smith` (`ideographic-space`). `source`: Refuses (`ideographic-space`).
  - **Review.** Warns: nonstandard separator.
  - **To change it.** Beside Chinese, Japanese or Korean text it passes every preset; `ideographic-space=permit` keeps it beside Latin words.
- **Fullwidth letters**: `\u{FF33}\u{FF2F}\u{FF2E}\u{FF39}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** `width-forms=reject`, for identifier-like fields.
- **Vertical presentation forms of punctuation, such as U+FE35 for (**: `\u{FE35}\u{5C71}\u{FE36}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Notes: compatibility character.
  - **To change it.** A writing-system pack refuses them, and the refusal suggests `text-inspect clean --fold-width`, which turns them into ordinary punctuation.
- **A superscript two or three ending a unit symbol, as in square metres**: `m\u{00B2}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** None: The Unicode Standard (22.4) names it the usual spelling of area and volume units, and every writing-system pack admits it.
- **A subscript digit in a chemical formula, as in CO2**: `CO\u{2082}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** None: every writing-system pack admits it, and `nfkc` folds it to an ordinary digit.
- **Mathematical bold letters**: `\u{1D41A}\u{1D41B}`
  - **Presets.** `prose`: Passes. `label`: Refuses (`styled-alphanumerics`). `source`: Passes.
  - **Review.** Warns: styled lookalike.
  - **To change it.** `styled-alphanumerics=reject`.
- **A Roman numeral character, such as U+2167 for VIII**: `\u{2167}`
  - **Presets.** `prose`: Passes. `label`: Refuses (`styled-alphanumerics`). `source`: Passes.
  - **Review.** Notes: compatibility character.
  - **To change it.** `styled-alphanumerics=reject`.
- **A parenthesized letter, such as U+249C for (a)**: `\u{249C}`
  - **Presets.** `prose`: Passes. `label`: Refuses (`styled-alphanumerics`). `source`: Passes.
  - **Review.** Notes: compatibility character.
  - **To change it.** `styled-alphanumerics=reject`.
- **A digit with a full stop, such as U+2488 for 1.**: `\u{2488}`
  - **Presets.** `prose`: Passes. `label`: Refuses (`styled-alphanumerics`). `source`: Passes.
  - **Review.** Notes: compatibility character.
  - **To change it.** `styled-alphanumerics=reject`.
- **A word spelled entirely with Cyrillic lookalikes of Latin letters**: `\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** A writing-system pack, such as `latin-text`, keeps other scripts out of a field.
- **The same word in a host name**: `\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}.com`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** No preset reads host names; compare the host in the application.
- **A direction mark at the end of a right-to-left name**: `\u{05E9}\u{05DC}\u{05D5}\u{05DD}\u{200F}`
  - **Presets.** `prose`: Passes. `label`: Refuses (`direction-marks`). `source`: Refuses (`direction-marks`).
  - **Review.** Notes: direction mark.
  - **To change it.** `direction-marks=reject`; reviewed localization data checked with `source` permits it.
- **Two of the same direction mark in a row**: `\u{05E9}\u{05DC}\u{05D5}\u{05DD}\u{200E}\u{200E} 5`
  - **Presets.** `prose`: Removes U+200E (`paste-debris`). `label`: Refuses (`direction-marks`). `source`: Refuses (`direction-marks`).
  - **Review.** Notes: direction mark.
  - **To change it.** `paste-debris=reject` refuses the second instead of removing it.
- **Two different direction marks in a row**: `\u{05E9}\u{05DC}\u{05D5}\u{05DD}\u{200F}\u{200E} 5`
  - **Presets.** `prose`: Passes. `label`: Refuses (`direction-marks`). `source`: Refuses (`direction-marks`).
  - **Review.** Notes: direction mark.
  - **To change it.** `direction-marks=reject`.
- **A word joiner between two characters, as in base+delta**: `base\u{2060}+delta`
  - **Presets.** `prose`: Passes. `label`: Removes U+2060 (`word-joiners`). `source`: Refuses (`word-joiners`).
  - **Review.** Notes: word joiner.
  - **To change it.** `word-joiners=reject`.
- **A thin space bracketed by word joiners**: `a\u{2060}\u{2009}\u{2060}b`
  - **Presets.** `prose`: Passes. `label`: Repairs to `a b` (`space-variants`, `word-joiners`). `source`: Refuses (`word-joiners`).
  - **Review.** Notes: space variant, word joiner.
  - **To change it.** `word-joiners=reject`.
- **A soft hyphen inside a word**: `ig\u{00AD}nore`
  - **Presets.** `prose`: Passes. `label`: Removes U+00AD (`soft-hyphens`). `source`: Refuses (`soft-hyphens`).
  - **Review.** Notes: soft hyphen.
  - **To change it.** `soft-hyphens=reject`.
- **Two soft hyphens in a row**: `ig\u{00AD}\u{00AD}nore`
  - **Presets.** `prose`: Removes U+00AD (`paste-debris`). `label`: Removes 2 U+00AD (`soft-hyphens`). `source`: Refuses (`soft-hyphens`).
  - **Review.** Notes: soft hyphen.
  - **To change it.** `paste-debris=reject` refuses the second instead of removing it.
- **A zero-width space inside a Latin word**: `ig\u{200B}nore`
  - **Presets.** `prose`: Removes U+200B (`paste-debris`). `label`: Removes U+200B (`paste-debris`). `source`: Refuses (`invisibles`).
  - **Review.** Warns: hidden spacing.
  - **To change it.** `paste-debris=reject` refuses it instead of removing it.
- **A zero-width space between Thai words**: `\u{0E15}\u{0E32}\u{200B}\u{0E01}\u{0E25}\u{0E21}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** None: it marks the break between words.
- **Two zero-width spaces between Thai words**: `\u{0E15}\u{0E32}\u{200B}\u{200B}\u{0E01}\u{0E25}\u{0E21}`
  - **Presets.** `prose`: Removes U+200B (`paste-debris`). `label`: Removes U+200B (`paste-debris`). `source`: Refuses (`invisibles`).
  - **Review.** Warns: hidden spacing.
  - **To change it.** `paste-debris=reject` refuses the second instead of removing it.
- **A non-joiner before a Hebrew meteg, which places the meteg**: `\u{05D0}\u{05B2}\u{200C}\u{05BD}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** None: it is a documented spelling.
- **An Arabic vowel mark after a non-joiner, where it belongs before it**: `\u{0645}\u{06CC}\u{200C}\u{064E}\u{062E}\u{0648}`
  - **Presets.** `prose`: Refuses (`invisibles`). `label`: Refuses (`invisibles`). `source`: Refuses (`invisibles`).
  - **Review.** Warns: unjustified joiner.
  - **To change it.** Refused by every preset.
- **Variation selectors after their registered bases**: `\u{263A}\u{FE0F}\u{2764}\u{FE0E}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Notes: emoji.
  - **To change it.** None: each pair is a registered spelling; a writing-system pack refuses those symbols.
- **An ideographic variation selector after its registered base**: `\u{845B}\u{E0100}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** A writing-system pack admits only its own spellings.
- **U+FE0F after an emoji that has no registered pair, such as U+1F99C PARROT**: `\u{1F99C}\u{FE0F}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Notes: emoji.
  - **To change it.** `emoji=reject` refuses the emoji.
- **A variation selector after a letter that has no registered variant**: `a\u{FE0F}`
  - **Presets.** `prose`: Refuses (`invisibles`). `label`: Refuses (`invisibles`). `source`: Refuses (`invisibles`).
  - **Review.** Warns: unexplained variation selectors.
  - **To change it.** Refused by every preset.
- **A run of variation selectors after a letter**: `A\u{FE00}\u{FE01}\u{FE02}`
  - **Presets.** `prose`: Refuses (`invisibles`). `label`: Refuses (`invisibles`). `source`: Refuses (`invisibles`).
  - **Review.** Warns: unexplained variation selectors.
  - **To change it.** Refused by every preset.
- **A skin-tone swatch on its own**: `cp="\u{1F3FB}"`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Notes: emoji.
  - **To change it.** `emoji=reject`.
- **A skin-tone swatch directly after a space**: `a \u{1F3FB}b`
  - **Presets.** `prose`: Refuses (`detached-marks`). `label`: Refuses (`detached-marks`). `source`: Passes.
  - **Review.** Warns: detached combining mark; notes: emoji.
  - **To change it.** `detached-marks=reject`.
- **A prepended concatenation mark, such as U+0600 ARABIC NUMBER SIGN, before digits**: `\u{0600}\u{0661}\u{0662}\u{0663}`
  - **Presets.** `prose`: Passes. `label`: Passes. `source`: Passes.
  - **Review.** Nothing.
  - **To change it.** None: it is a visible sign.
- **U+2028 LINE SEPARATOR between words**: `a\u{2028}b`
  - **Presets.** `prose`: Refuses (`nonstandard-separators`). `label`: Refuses (`line-breaks`, `nonstandard-separators`). `source`: Refuses (`nonstandard-separators`).
  - **Review.** Warns: nonstandard separator.
  - **To change it.** Refused by every preset.
- **U+2800 BRAILLE PATTERN BLANK between words outside Braille**: `x \u{2800} y`
  - **Presets.** `prose`: Passes. `label`: Refuses (`blank-substitutes`). `source`: Refuses (`blank-substitutes`).
  - **Review.** Warns: blank substitute.
  - **To change it.** `blank-substitutes=reject`.
- **U+3164 HANGUL FILLER alone**: `\u{3164}`
  - **Presets.** `prose`: Refuses (`invisibles`). `label`: Refuses (`blank`, `invisibles`). `source`: Refuses (`invisibles`).
  - **Review.** Warns: invisible character.
  - **To change it.** Refused by every preset.
- **U+FFFC OBJECT REPLACEMENT CHARACTER**: `a\u{FFFC}b`
  - **Presets.** `prose`: Refuses (`object-replacements`). `label`: Refuses (`object-replacements`). `source`: Refuses (`object-replacements`).
  - **Review.** Warns: object placeholder.
  - **To change it.** Refused by every preset.
- **U+FFFD REPLACEMENT CHARACTER**: `a\u{FFFD}b`
  - **Presets.** `prose`: Refuses (`replacement-characters`). `label`: Refuses (`replacement-characters`). `source`: Passes.
  - **Review.** Warns: replacement character.
  - **To change it.** `replacement-characters=reject`; `source` leaves it to the review ([Replacement characters](#replacement-characters)).
- **An unassigned code point, such as U+0378**: `a\u{0378}b`
  - **Presets.** `prose`: Refuses (`unassigned`). `label`: Refuses (`unassigned`). `source`: Refuses (`unassigned`).
  - **Review.** Warns: unassigned character.
  - **To change it.** Refused by every preset.
- **A private-use character, such as U+E000**: `a\u{E000}b`
  - **Presets.** `prose`: Refuses (`private-use`). `label`: Refuses (`private-use`). `source`: Passes.
  - **Review.** Notes: private-use character.
  - **To change it.** `private-use=reject`; `source` keeps icon-font characters.
- **A byte-order mark at the start of a file**: `\u{FEFF}a`
  - **Presets.** `prose`: Removes U+FEFF (`paste-debris`). `label`: Removes U+FEFF (`paste-debris`). `source`: Passes, reading U+FEFF as the encoding.
  - **Review.** Notes: file signature.
  - **To change it.** `bom=text` checks the signature as text, which `source` then refuses.
- **A byte-order mark before the #! of a script**: `\u{FEFF}#!/bin/sh`
  - **Presets.** `prose`: Removes U+FEFF (`paste-debris`). `label`: Removes U+FEFF (`paste-debris`). `source`: Refuses (`invisibles`).
  - **Review.** Warns: byte-order mark before #!.
  - **To change it.** Save the script without the signature.
- **A form feed alone on its line, as a page break**: `a\u{000A}\u{000C}\u{000A}b`
  - **Presets.** `prose`: Refuses (`controls-except-tab-lf`). `label`: Refuses (`controls-except-lf`, `line-breaks`). `source`: Passes.
  - **Review.** Warns: control character.
  - **To change it.** `source-controls` passes it; the other control rules refuse it.
- **A form feed with text on its line**: `a\u{000C}b`
  - **Presets.** `prose`: Refuses (`controls-except-tab-lf`). `label`: Refuses (`controls-except-lf`, `line-breaks`). `source`: Refuses (`source-controls`).
  - **Review.** Warns: control character.
  - **To change it.** Refused by every preset.
<!-- END GENERATED: preset-matrix -->

Fullwidth forms are everyday Japanese and Chinese writing: 103 of 997 Japanese corpus sentences contain them, and 40 of the 54 hand-made Japanese display names in the test battery contain one other than the ideographic space. [Width forms](#width-forms) · [Test battery](../tools/README.md#check-a-rule-pack-or-preset-change-against-the-battery)

### Account names and identifiers

None of the presets is an account-name check. `label` is for display fields, and a writing-system pack is not an identifier grammar: `latin-text` admits more than a hundred letters that UTS #39 lists as confusable with ASCII. For an ASCII account name, check the application's exact grammar, its length and its uniqueness in the application's own code:

```rust
/// An account name: 3 to 32 of a-z, 0-9 and _, unique among the existing names.
fn valid_account_name(name: &str, taken: &std::collections::HashSet<String>) -> bool {
    (3..=32).contains(&name.len())
        && name.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
        && !taken.contains(name)
}
```

An international identifier needs more than any single check here:

- choose an identifier specification, such as the UTS #39 identifier profile;
- derive comparison keys under an explicit, versioned algorithm;
- enforce uniqueness in the namespace that owns the names;
- keep the original spelling for display;
- review collisions when migrating existing names.

PRECIS, the IETF framework for usernames, is practically dead: its working group closed in 2017, its tables stop at Unicode 6.3, and the XMPP software that should use it mostly still runs its predecessor. text-policy keeps its ideas. [PRECIS and UTS #39](evidence/standards/parity.md)

text-policy ships no username preset and no table of lookalike letters: which spellings a namespace treats as the same is a decision of that namespace. [UTS #39 identifier profile](https://www.unicode.org/reports/tr39/tr39-34.html#General_Security_Profile)

Inspect legal name records without repairs to keep their exact spelling. On refusal, show the author which character or span was refused and where it is, and keep the rule ID in logs. The list below states what each preset's rules stop; [Presets](../spec/policy-string-1.md#presets) lists each preset's exact actions.

<!-- BEGIN TABLE: field-rules -->
- **`cr`** (Repairs, prose and labels only): Windows and old Mac line endings (CRLF and CR), which make the same text compare differently from text with plain line feeds. Repair converts each to a line feed (LF).
- **`soft-hyphens`** (Repairs, labels only; refuses, source text only): Invisible marks that tell a renderer where a word may break with a hyphen. They can also give the same displayed word another spelling for search or comparison. Repair removes them.
- **`paste-debris`** (Repairs, prose and labels only): A byte-order mark at the start, word joiners beside a space or another invisible character, and unwanted zero-width spaces that copying can leave inside text, and zero-width non-joiners beside a space, punctuation or a text boundary. A zero-width space that separates Thai, Khmer, Lao, Myanmar or Japanese kana words, or a zero-width space or word joiner between two Hangul compatibility jamo, passes, and of several zero-width spaces in a row there one is kept. A byte-order mark inside the text is left to the check for invisible characters, because it can be an old no-break space or the signature of a joined file. Repair removes them.
- **`word-joiners`** (Repairs, labels only; refuses, source text only): Invisible marks between two characters that ask a renderer never to break the line there, such as between a word and a plus sign, or on both sides of a thin space. Repair removes them.
- **`space-variants`** (Repairs, labels only): Spaces that differ in width or prevent a line break, and can give text another spelling for comparison. Repair replaces each with an ordinary space.
- **`ideographic-space`** (Repairs, labels only; refuses, prose and source text only): A wide ideographic space with no Chinese, Japanese or Korean text beside it, which Japanese input methods type for the space bar, so it appears between Latin words and in code, where it looks like an ordinary space but breaks a command. Repair replaces each with an ordinary space.
- **`hyphen-variants`** (Repairs, labels only): Typographic hyphens, including the nonbreaking hyphen that keeps parts of a name or number on one line. Repair replaces each with an ordinary hyphen (-).
- **`apostrophe-variants`** (Repairs, labels only): An acute accent typed between two letters for an apostrophe, as in don´t; it reads as an apostrophe but compares and searches as different text. Repair replaces each with U+2019 RIGHT SINGLE QUOTATION MARK.
- **`latin-ligatures`** (Repairs, labels only): Latin ligatures such as fl written as one character, which read the same as their letters but compare and search as different text; copying from a PDF often brings them. Repair writes each as its letters, as NFKD does.
- **`non-nfc`** (Repairs, prose and labels only): Characters spelled other than in Unicode's standard form (NFC), which look the same but compare as different text. Usually NFC writes a letter and its accent as one character; for some, such as Hindi letters with a nukta, it writes them as two, so the text can grow. Repair rewrites each in Unicode's standard form (NFC).
- **`repertoire`** (Refuses): Characters outside the packs you chose, such as symbols, emoji and other writing systems.
- **`direction-overrides`** (Refuses): Characters that force the text after them to display in one direction, letters included, so a name ending in .exe can appear to end in .png and code can read differently from how it runs.
- **`direction-isolates`** (Refuses): Characters that set a span of text apart with its own direction, and the character that closes it. A whole span can move, so code can read differently from how it runs; programs that format messages add them themselves.
- **`direction-embeddings`** (Refuses): Characters that open a span of text in one direction, and the character that closes it, an older way to set a placeholder's direction in translations. In code a single one can reorder what is shown, so 1 - 2 reads as 2 - 1.
- **`direction-marks`** (Refuses, labels and source text only): Invisible marks that set the direction of neighboring text. Inside a value they can reorder what is shown, so a file name ending in .exe can read as .png in a right-to-left context; at the start of a file one can turn a whole paragraph around in a viewer.
- **`invisibles`** (Refuses): Invisible formatting characters that can hide data or split words for matching. Some writing systems and emoji need joiners. Soft hyphens, direction marks and controls, and hidden tag text have rules of their own.
- **`controls-except-tab-lf`** (Refuses, prose only): Control characters such as escape or Ctrl+C, which terminals and programs can treat as commands. Tabs and line breaks pass.
- **`controls-except-lf`** (Repairs, labels only): Control characters such as tab, escape or Ctrl+C, which terminals and programs can treat as commands. Line feeds pass. Repair replaces each tab with a space; other controls stay refused.
- **`source-controls`** (Refuses, source text only): Control characters such as escape or Ctrl+C, which terminals and programs can treat as commands. Tabs, line breaks and a page break alone on its line pass.
- **`tag-payloads`** (Refuses): Hidden text written in invisible tag characters, which software reads but people cannot see. The three RGI subdivision flags (England, Scotland and Wales), built from these characters, still pass.
- **`private-use`** (Refuses, prose and labels only): Characters whose look depends on a particular font or app, so readers elsewhere see something else.
- **`unassigned`** (Refuses): Character codes Unicode has not assigned or has reserved, which have no defined meaning as text.
- **`object-replacements`** (Refuses): Placeholders for an embedded object, such as an image, that copying left behind without the object.
- **`replacement-characters`** (Refuses, prose and labels only): Replacement characters (U+FFFD), which mean an earlier decoding step failed on some bytes and replaced them, so the original character is lost.
- **`nonstandard-separators`** (Refuses): Unusual separators, the Unicode line and paragraph separators and the Ogham space outside Ogham text, which programs show inconsistently and which can carry hidden data.
- **`detached-marks`** (Refuses, prose and labels only): Accents and other combining marks with no letter to attach to, which can stack onto neighboring text or show as stray symbols.
- **`excessive-marks`** (Refuses, prose and labels only): Stacks of seven or more marks on one letter, which can spill over neighboring lines.
- **`blank`** (Refuses, labels only): Text made only of spaces or blank-looking characters, which looks empty but counts as filled in. Empty text does not match.
- **`blank-substitutes`** (Refuses, labels and source text only): Characters that show as empty space but are neither whitespace nor invisible formatting, such as the blank Braille pattern, used to fake an empty or spaced value. Each passes in the writing that uses it, such as Braille text.
- **`line-end-whitespace`** (Repairs, prose only): Spaces or tabs at line ends, which the display hides and which can carry hidden data. Repair trims them.
- **`outer-whitespace`** (Repairs, labels only): Spaces and line breaks around a label, which the display discards and which can carry hidden data. Repair trims them.
- **`line-breaks`** (Refuses, labels only): Line breaks, which a one-line label cannot show and which can make one entry look like several.
- **`repeated-spaces`** (Repairs, labels only): Runs of two or more spaces inside a label, which display as one space and can carry hidden data. Repair replaces each run with one space, or one U+3000 if it is all U+3000.
- **`styled-alphanumerics`** (Refuses, labels only): Letters and digits in encoded styles, such as bold A or circled 1, which filters can miss and screen readers read poorly.
- **`mixed-script-words`** (Refuses, labels only): Words that mix writing systems to pass as another word, such as paypal with a Cyrillic a.
<!-- END TABLE: field-rules -->

`prose` permits styled letters and digits, which are ordinary in maths and units such as m² and ℝ, words that mix writing systems, which matched 1 of 7,976 edited sentences in eight languages, direction marks and blank characters that are not spaces. `label` refuses them, because display names are a spoofing target. Add either rule to a prose field that needs it, with `action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)` on the builder or in a short form such as `prose:any:mixed-script-words=reject`. The inspector and debugger then name it `prose, modified (rejects mixed-script-words)`. [What fields decide in multilingual text](evidence/corpus/incidence.md#what-fields-decide)

## Build a policy and pin it

A preset constructs a rule map; the policy does not keep it. `PolicyBuilder::preset` fills the rule map with the preset's expansion, each later `action` sets one rule's action (`Action::Permit` removes the rule), and the repertoire is unrestricted until `repertoire` sets packs. The policy is identified by its pinned string, `policy.as_str()`, which spells out every rule it uses, and two policies are equal when their strings are. Store that string and read it back with `Policy::parse`, which accepts only the exact pinned spelling:

```rust
use text_policy::{Action, Edition, Policy, PolicyBuilder, PresetId, RuleId};

let policy = PolicyBuilder::new(Edition::U18)
    .preset(PresetId::LABEL)
    .build()?;
assert_eq!(policy.preset(), Some(PresetId::LABEL)); // a label derived from the rule map
let stored = policy.as_str().to_owned(); // store this, never "label"
assert_eq!(Policy::parse(&stored)?, policy);
assert!(Policy::parse("label:any").is_err()); // a short form is not a stored policy

let custom = policy
    .into_builder()
    .action(RuleId::MIXED_SCRIPT_WORDS, Action::Permit)
    .build()?;
assert_eq!(custom.preset(), None); // shown as "label, modified (permits mixed-script-words)"
```

A preset name or a short form such as `label:any` names no edition. `text-inspect --policy-string` and debugger links expand a short form under the newest edition the build installs, and `Policy::parse_or_expand` under the edition its caller passes, so the same short form can name a different policy after an upgrade. A stored pinned string never changes meaning. `policy.preset()` names the preset whose expansion equals the policy's rule map exactly, whatever its repertoire, limits and BOM handling, and the inspector and debugger show that name, or describe the policy by what it checks, such as `label, modified (permits mixed-script-words)` or `Selected checks (rejects direction-overrides)`. A preset's expansion never changes: a new recommendation gets a new preset ID, and a stored policy keeps its own rule map. To refuse hidden characters a preset would silently delete while keeping substituting and `White_Space`-trimming repairs (such as normalizing thin spaces in section numbers or CRLF line endings), call `.refuse_hidden_deletions()` (`tp_policy_builder_refuse_hidden_deletions()` in C, `refuse_hidden_deletions=True` in Python, `refuseHiddenDeletions: true` in JavaScript, `--refuse-hidden-deletions` in `text-inspect`) after selecting the preset and before any explicit rule overrides. It flips only the four repairs that delete default-ignorable or format (`Cf`) characters (`direction-marks`, `paste-debris`, `soft-hyphens` and `word-joiners`) from `repair` to `reject`. The resulting `tp1:` string spells out every action explicitly, and a pinned `tp1:` string—not a preset name—is what freezes a policy. [Repair priority](../spec/core-1.md#repair-priority) · [Presets](../spec/policy-string-1.md#presets) · [Short forms](../spec/policy-string-1.md#short-forms) · [What an ID promises](#what-an-id-promises)

## Admitting accepted text again

Under `prose`, `label` or `source`, with any repertoire, admitting an accepted text again passes it with the same bytes and no repairs; `source` repairs nothing, so its accepted text is always the decoded input. That holds for the presets' exact rule maps, not for every rule map. An unrestricted policy that only repairs `line-end-whitespace` accepts `"a \u{0301} \n"` as `"a \u{0301}\n"` and then refuses that output:

```rust
use text_policy::{Action, Admission, ConflictCause, Edition, Options, PolicyBuilder, Reason, RuleId};

let caps = Options::for_max_input(1024);
let trim_only = PolicyBuilder::new(Edition::U18)
    .action(RuleId::LINE_END_WHITESPACE, Action::Repair)
    .build()?;
let Admission::Pass(once) = trim_only.admit("a \u{0301} \n", &caps)? else { unreachable!() };
assert_eq!(once.as_str(), "a \u{0301}\n");
let Admission::Refuse(again) = trim_only.admit(once.as_str(), &caps)? else { unreachable!() };
assert_eq!(
    *again.violations()[0].reason(),
    Reason::RepairConflict {
        id: RuleId::LINE_END_WHITESPACE,
        cause: ConflictCause::ChangesGraphemeSegmentation,
    },
);
```

In the output, the space left before the line feed carries the combining acute accent (U+0301), and trimming it would attach the accent to the `a`, which changes the grapheme clusters outside the repair. `prose` refuses the original text at the candidate check, through `detached-marks`. Check a custom rule map on its own accepted outputs before relying on re-entry. [Idempotence](../spec/core-1.md#idempotence) · [`idempotence_for_named_fields_and_custom_counterexample` in properties.rs](../tests/properties.rs)

## Length limits

`limit(unit, LimitBounds { min, max })` sets inclusive bounds for one unit, measured on the accepted value after every repair and NFC. Use `Some(n)` for a bound and `None` for an open end. Calling `limit` again for the same unit replaces both bounds, so set a unit's minimum and maximum in one call; two `None`s remove its limit. Limits in different units apply together, and every bound is at most `MAX_POLICY_INT`, 9,007,199,254,740,991. A limit belongs to the policy and refuses; a cap belongs to the call and gives an error. [Choose a count](design.md#choose-a-count)

NFC can lengthen a text as well as shorten it: it composes, decomposes and reorders. Of 997 Hindi corpus sentences, 90 change under NFC and 88 of them grow, because NFC decomposes the nukta letters U+0958 to U+095F into a letter and U+093C; NFC also decomposes Hebrew presentation forms and reorders Arabic marks. Measure limits on the accepted text, which is what they count.

Count in the destination's unit. HTML `maxlength` counts UTF-16 code units, so a grapheme maximum can admit text the field silently truncates. [Units by destination](design.md#choose-a-count) · [Where to check](destinations.md#where-to-check)

## Writing-system packs

`repertoire` rejects text outside the union of the selected packs. Each pack is a selector: it picks letters and spellings from the edition's Unicode data and applies its own exclusions and additions. Its membership follows the edition, so a Unicode upgrade arrives as a new edition under the same pack ID, while a change to the selector or its lists gets a new pack ID. [What an ID promises](#what-an-id-promises)

Pass `Repertoire::packs(PackSet::new([PackId::LATIN_TEXT, PackId::GREEK_TEXT])?)` to the builder's `repertoire`, or `Repertoire::packs(PackId::LATIN_TEXT.into())` for one pack; in a short form, join packs with `+` in any order, as in `label:latin-text+greek-text`; the pinned string sorts them. Repeating a pack has no effect in the builder and is refused in a short form. `policy.repertoire()` reports the selected repertoire. The repertoire is checked on the candidate, after the preliminary repairs and before NFC, and again on the output. `label` refuses words that mix writing systems whatever the packs; add `mixed-script-words` to `prose` to do the same there.

No pack covers Persian or Hebrew spelling contexts, Devanagari, Thai or the many other writing systems whose spelling models nobody has reviewed here yet. For those fields keep the unrestricted repertoire, the default, which every preset accepts: the rules still refuse hidden, direction-changing and control characters. `arabic-script` provides script membership only (`-script` rather than `-text`), without spelling judgments. A `-text` pack for a writing system arrives only with a reviewed spelling model, real positive and negative examples, a corpus comparison and a reviewer.

No pack includes emoji either, on purpose: a pack is a writing system's spelling, and emoji, with their joiners, selectors, skin tones and flags, are none. A pack-only repertoire therefore refuses every emoji. You can add explicit eligible scalar spans to a repertoire with `+uXXXX` or `+uXXXX..uYYYY` (up to 64 canonical sorted and coalesced spans, never overriding rules; controls, `White_Space`, non-PCM `Cf`, combining marks, `Co`, `Cn`, noncharacters, and `NFC_QC != Yes` scalars are ineligible), or accept any writing system: the preset with no packs, as `label:any`, or a custom policy with the rules the field needs, whose pinned `tp1:` string has `any` as its repertoire. `mixed-script-words`, which `label` selects, still refuses a word that mixes writing systems. The refusal of an emoji under packs names both ways. [Policy strings](../spec/policy-string-1.md)

- **Every pack**
  - **Scripts.** The shared characters, whatever the script
  - **Spelling model.** Single scalars
  - **Notable inclusions.** ASCII space, digits, punctuation and symbols; LF; curly quotes `‘ ’ ‚ “ ” „` and guillemets `« » ‹ ›`; en and em dash, U+2015 HORIZONTAL BAR, and `…`; `¿ ¡`; `·` of Catalan; the symbols `× ÷ ± © ® ™ • † ‡ ‰ ‱ ° § ¶ ¦ ≤ ≥`; U+2212 MINUS SIGN, which ICU writes in negative numbers for Finnish, Swedish, Norwegian, Estonian, Lithuanian and Slovenian; `≈ ≃ ≠ ≡ ∞ √ ⋅ ∈ ∆ ∴`, the primes `′ ″`, the superscript and subscript digits, as in `m²` and `CO₂`, the fractions `¼ ½ ¾` and U+2150–U+215E with U+2044 FRACTION SLASH, `µ ℃ ℉ №` and the angle brackets `⟨ ⟩`; the arrows `← → ↑ ↓ ⇐ ⇒ ⇔`, the bullets `● ◦ ‣ ⁃`, the check marks `✓ ✗`, the music signs `♭ ♮ ♯` and the light box-drawing lines `─ │ ┌ ┐ └ ┘ ├ ┤ ┬ ┴ ┼` of plain-text diagrams; every currency sign (`Sc`) but the fullwidth, halfwidth and small forms; and the hyphens U+2010 and U+2011, which `prose` keeps and `label` folds before the pack check. Controls (`Cc`), `White_Space` (including TAB and no-break or typographic spaces) and non-PCM format characters (`Cf`, including U+00AD SOFT HYPHEN, joiners, direction marks and U+2060) are delegated to their dedicated rules when the policy contains a rule governing that class
  - **Notable exclusions.** The arrows U+2194 and U+2195 and the square U+25AA, which are emoji and so the `emoji` rule's to decide; the spacing accents `´ ¨ ˚`, which stand in for apostrophes and quotes by mistake; mathematical alphanumerics; default ignorables that are not non-PCM `Cf` (such as variation selectors); letters that NFC changes; letters tagged `<font>`, `<super>`, `<sub>`, `<circle>`, `<square>`, `<wide>` or `<narrow>`; the OHM, ANGSTROM and KELVIN signs and U+037E GREEK QUESTION MARK; the marks U+0340, U+0341, U+0343 and U+0344, which never occur in NFC text
  - **Examples.** `12 × 3 = 36 €`, `«\u{00A0}42\u{00A0}»`, `\u{2212}5`, `m\u{00B2}`, `CO\u{2082}`, `A \u{21D2} B`, `\u{251C}\u{2500}\u{2500} src`

The packs take what each language's own writers write from CLDR 49. Every letter of the main exemplars of the locales a pack serves, and its uppercase, is in the pack, and each letter with marks there is one of its spellings, with its canonically equivalent forms; so are the punctuation exemplars, the numbers exemplars and the Latin-digit number symbols of those locales. The main exemplars are the letters a language needs; the auxiliary ones, letters of foreign names and loanwords, are not used. A locale is served by the pack of its script, and `east-asian-text` by Japanese, Korean, Chinese, Traditional Chinese and Cantonese in both scripts. The extract and the CLDR exemplars a pack still refuses on purpose, each with its reason, are in [tools/cldr](../tools/cldr/exclusions.toml), whose check fails on any other refusal. [CLDR 49 exemplar characters](https://cldr.unicode.org/translation/core-data/exemplars)
- **`arabic-script`, Arabic script**
  - **Languages.** Arabic, Persian, Urdu and other Arabic-script languages (script membership only, no language-specific spelling judgments)
  - **Scripts.** Arabic letters (`Lo`) marked `Identifier_Status=Allowed` (155 letters)
  - **Spelling model.** `-script` (script membership only): any sequence of the twelve basic combining marks (U+064B..U+0655 and U+0670) on an admitted Arabic `Lo` base passes; detached marks and marks on non-Arabic bases are refused
  - **Notable inclusions.** The 155 `Allowed` Arabic `Lo` letters; Arabic-Indic digits (U+0660–U+0669) and Extended Arabic-Indic digits (U+06F0–U+06F9); seven TUS 18.0 section 9.2 punctuation marks (U+060C, U+061B, U+061F, U+06D4, U+066A, U+066B, U+066C); and the shared characters
  - **Notable exclusions.** Arabic Presentation Forms (U+FB50–U+FDFF, U+FE70–U+FEFF), which are compatibility duplicates folded by `nfkc` (suggested cleaning offers `nfkc` when `arabic-script` refuses one; or add the four presentation-form spans explicitly); tatweel U+0640 (opt in with `+u0640`); Sindhi punctuation U+06FD–U+06FE (opt in with `+u06fd..u06fe`); Quranic and other specialized combining marks
  - **Examples.** `\u{0645}\u{064E}\u{0631}\u{0652}\u{062D}\u{064E}\u{0628}\u{064B}\u{0627}`, `\u{0662}\u{0660}\u{0662}\u{0666}`
- **`latin-text`, Latin text**
  - **Languages.** English, French, German, Spanish, Portuguese, Italian, Dutch, Polish, Czech, Hungarian, Romanian, Turkish, Welsh, Icelandic, Swedish, Lithuanian, Vietnamese, Hawaiian, Yoruba, Ewe, Lingala, Bassa, Ewondo, Aghem, Nuer, Tamazight and Guarani, among the CLDR locales written with Latin letters; not Navajo, which CLDR 49 has no locale for
  - **Scripts.** Letters (`L*`) whose primary script is Latin
  - **Spelling model.** Precomposed-canonical, and the CLDR spellings with no precomposed letter, such as Yoruba `ẹ́` (`U+1EB9 U+0301`), `m̄` (`U+006D U+0304`), Dutch `íj́` (`U+00ED U+006A U+0301`) and Bassa `a᷆` (`U+0061 U+1DC6`)
  - **Notable inclusions.** U+02BC, the one `Identifier_Status=Allowed` Common or Inherited letter with `Latn` in `Script_Extensions`; Hawaiian ʻokina U+02BB; U+02B9 MODIFIER LETTER PRIME and U+02BA MODIFIER LETTER DOUBLE PRIME, which romanize the Cyrillic soft and hard signs in names, as the [ALA-LC Russian table](https://www.loc.gov/catdir/cpso/romanization/russian.pdf) writes them and the [Unicode names list](https://www.unicode.org/Public/18.0.0/ucd/NamesList.txt) notes; the ordinals `ª º`, the French ordinal letters `ᵉ ʳ ˢ ᵈ` of `1ᵉʳ` and the other ordinal letters of CLDR's numbers exemplars; Tamazight `gʷ kʷ` with U+02B7; ordinary compatibility letters such as Dutch `Ĳ`; the lowercase spellings of SpecialCasing.txt, `i̇` from U+0130 and Lithuanian `i̇̀ i̇́ i̇̃`, also on `j` and `į`, as `"\u{00CD}".toLocaleLowerCase("lt")` writes them; Guarani `g̃ G̃`, a letter of the alphabet the Guarani Language Academy approved in 2015; the CLDR punctuation of Latin locales, such as Irish `⁊` U+204A and the figure dash U+2012
  - **Notable exclusions.** Letters only in CLDR's auxiliary exemplars; Navajo spellings with no precomposed letter
  - **Examples.** `Renée`, `Ĳsselmeer`, `ʻōlelo Hawaiʻi`, `Ọ̀yọ́`, `1ᵉʳ`, `i\u{0307}\u{0301}` [Guarani alphabet, ABC Color, 2015](https://www.abc.com.py/nacionales/guarani-con-alfabeto-oficial-1424011.html) · [SpecialCasing.txt](https://www.unicode.org/Public/18.0.0/ucd/SpecialCasing.txt)
- **`greek-text`, Greek text**
  - **Languages.** Modern Greek, and polytonic Greek as in Ancient Greek texts
  - **Scripts.** Greek letters marked `Identifier_Status=Allowed`
  - **Spelling model.** Precomposed-canonical
  - **Notable inclusions.** The polytonic letters of Greek Extended (U+1F00–U+1FFF) that NFC keeps, such as `ἀ` and `ᾳ`; the uppercase of CLDR's polytonic letters that have no precomposed capital, such as `Ϊ́` (`U+0399 U+0308 U+0301`) and `Υ̓` (`U+03A5 U+0313`), as upper-casing writes them
  - **Notable exclusions.** Obsolete letters such as the archaic digamma `ϝ`; `Not_NFKC` forms such as `ϐ`
  - **Examples.** `Καλημέρα`, `ἀρετή`, `α\u{0345}\u{0301}`
- **`cyrillic-text`, Cyrillic text**
  - **Languages.** Russian, Ukrainian, Belarusian, Bulgarian, Serbian, Macedonian, Kazakh and Mongolian, among others written with Cyrillic letters
  - **Scripts.** Cyrillic letters marked `Allowed`
  - **Spelling model.** Precomposed-canonical, and Russian stress marks: a vowel `а е и о у ы э ю я`, small or capital, followed by U+0301 COMBINING ACUTE ACCENT, for which Unicode has no precomposed letters
  - **Notable inclusions.** Bulgarian `ѝ Ѝ`, whose grave accent tells the pronoun `ѝ` “her” from the conjunction `и` “and”; Macedonian `ѐ Ѐ`, as in `сѐ` “everything” against `се` “oneself”; Azerbaijani `ҝ Ҝ ҹ Ҹ`, from CLDR
  - **Notable exclusions.** `Restricted` archaic letters
  - **Examples.** `за\u{0301}мок` “castle” against `замо\u{0301}к` “lock”
- **`east-asian-text`, East Asian text: Han, kana and Hangul**
  - **Languages.** Chinese (Han characters), Japanese (Han, hiragana and katakana) and Korean (Hangul)
  - **Scripts.** Han, Hiragana, Katakana and Hangul letters marked `Allowed`, with more ideographs listed under Notable inclusions below
  - **Spelling model.** Precomposed-canonical, so a kana with a combining voicing mark passes, as in `か\u{3099}`; Hangul syllables, or the conjoining jamo that spell an admitted syllable, a partly composed syllable with its trailing consonant included; the halfwidth voicing marks U+FF9E and U+FF9F only after a halfwidth kana that takes them; U+3000 IDEOGRAPHIC SPACE only beside a letter of the pack, `〇`, a fullwidth form or `、 。 「 」 『 』 【 】 ・ 〜`
  - **Notable inclusions.** Ideographs listed in `kUnihanCore2020` or `kJIS0213`, such as `㶲`, `𠮟` and `﨑` (U+FA11, a unified ideograph without a canonical decomposition); `〇` U+3007, the one Han letter number marked `Allowed`; `々` and `〆`; the element names `鿔 鿭 𫟷 鿬 鿫`; Cantonese `糥` U+7CE5 from CLDR; standalone Hangul letters U+3131–U+3163; the CLDR punctuation of Japanese, Korean and Chinese, such as `、 。 「 」 『 』 【 】 ・ 〜`, the book-title marks `《 》 〈 〉`, `〔 〕 〖 〗`, the Japanese reference mark `※` U+203B and the Taiwanese name separator U+2027; U+3012 POSTAL MARK and U+266A EIGHTH NOTE; the fullwidth forms of ASCII U+FF01–U+FF5E; halfwidth katakana and their punctuation U+FF61–U+FF9D
  - **Notable exclusions.** The vertical and small presentation forms U+FE30–U+FE6F, legacy CNS 11643 compatibility characters that NFKC folds into the punctuation the pack admits; `𠮷` U+20BB7, a family-register variant of `吉` on none of the lists; `Not_NFKC` forms such as the kana digraph `ゟ` and archaic Hangul `ㅥ`; the 12 `Restricted` Hangzhou numerals; Bopomofo, which waits for a later pack revision
  - **Examples.** `佐々木`, `〆切`, `二〇二六年`, `〒100-0001`, `月～金`, `ﾀﾞ`, `ㄱ자`, `ㅋㅋㅋ`, `《红楼梦》`

A pack selects letters by primary script, or by `Script_Extensions` for Common and Inherited letters. Under the precomposed-canonical model, a letter with combining marks passes when it has the same canonical decomposition (NFD) as one admitted letter of the same pack, or is one of the pack's reviewed spellings, and that pack admits every scalar in it: its letters, the shared characters and the combining marks in the NFD of its letters. So reordered marks such as `α\u{0345}\u{0301}` and partial compositions such as `ϊ\u{0301}` pass, and NFC makes them `ᾴ` and `ΐ`.

A pack can refuse a real name: `east-asian-text` refuses the surname `𠮷田`, which Japan's family register accepts, and its owner cannot correct it. Leave packs out of display-name fields, and show a refused character to the user. A fullwidth Latin word such as `ｐａｙｐａｌ` passes a field that selects the East Asian pack; reject `width-forms` where that matters.

With `latin-text`, `prose` decides each of the 997 French sentences in the multilingual sample as an unrestricted repertoire does, and keeps their no-break and thin spaces. Selected with `latin-text`, the East Asian pack without its width forms refused 18 of 997 Japanese corpus sentences and 38 of the 54 hand-made Japanese display names; with them and the two symbols it refuses none of either. [What fields decide](evidence/corpus/incidence.md#what-fields-decide) · [Hidden channels in whitespace](#hidden-channels-in-whitespace) · [Width forms](#width-forms)

Sources: [UnicodeData.txt](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) · [Scripts.txt](../../bounded-unicode/tools/ucd-18.0.0/Scripts.txt) · [DerivedCoreProperties.txt](../../bounded-unicode/tools/ucd-18.0.0/DerivedCoreProperties.txt) · [DerivedNormalizationProps.txt](../../bounded-unicode/tools/ucd-18.0.0/DerivedNormalizationProps.txt) · [PropList.txt](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt) · [IdentifierStatus.txt](../../bounded-unicode/tools/ucd-18.0.0/IdentifierStatus.txt) · [UTS #39 18.0.0 identifier profile](https://www.unicode.org/reports/tr39/tr39-34.html#General_Security_Profile) · [Unihan_Selected.txt](../../bounded-unicode/tools/ucd-18.0.0/Unihan_Selected.txt) · [Unicode 18.0.0 Han repertoire](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-18/) · [Unicode normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points) · [Institute for Bulgarian Language](https://ibl.bas.bg/pishi_pravilno/bukva-i-s-udarenie-v-balgarskiya-ezik/) · [Macedonian orthography, 2nd edition, §325](https://pravopis.mk/sites/default/files/Pravopis-2017.PDF) · [Unicode, Cyrillic stress marks](https://www.unicode.org/L2/L2004/04101-cyrillic-stress.pdf) · [Korean orthography, 2017](https://www.law.go.kr/%ED%96%89%EC%A0%95%EA%B7%9C%EC%B9%99/%ED%95%9C%EA%B8%80%EB%A7%9E%EC%B6%A4%EB%B2%95/%282017-12%2C20170328%29) · [Unicode 18.0.0 Hangul Compatibility Jamo chart](https://www.unicode.org/Public/18.0.0/charts/PDF/U3130.pdf) · [Chinese Chemical Society periodic table](https://www.chemsoc.org.cn/a2613.html) · [Taiwan's National Academy for Educational Research element names](https://data.gov.tw/en/datasets/14843) · [2017 element-name encoding proposal](https://www.unicode.org/L2/L2017/17156r-wg2n4830-chem-term.pdf) · [MJ032129 family-register entry](https://moji.or.jp/mojikibansearch/info?MJ%E6%96%87%E5%AD%97%E5%9B%B3%E5%BD%A2%E5%90%8D=MJ032129)

A repertoire refusal says which of four things is wrong, through its match kind:

| Kind | Means | Location | Example under `latin-text` |
| --- | --- | --- | --- |
| `OutsideRepertoire { scalar }` | A character of a writing system or symbol set the packs do not cover | The character with the marks attached to it | `\u{0645}\u{064E}`, Arabic meem with fatha: one violation over both |
| `UnsupportedSpelling` | A letter the packs admit, with marks no pack spells | From the letter through its last mark | `q\u{0304}`, which no language writes |
| `InvalidMarkSequence` | A combining mark with no base character to attach to | The run of marks | `\u{0301}` at the start of the text or after a line break |
| `IdeographicSpaceContext` | U+3000 with no East Asian letter or listed punctuation beside it | The space | `John\u{3000}Smith`, with `east-asian-text` also selected |

A presenter groups `OutsideRepertoire` violations by the writing system of their scalar, such as “Arabic is outside the selected Latin text pack”, with the count of each. The record counts every repertoire violation exactly; a count per writing system is exact while the refusal keeps all its violations (`is_truncated()` is false) and a lower bound otherwise.

### Mixed-script words

`mixed-script-words` protects multi-pack fields against lookalike letters from different scripts in one word. It rejects `pаypal` with Cyrillic `а` and reports the entire word. A word is a maximal run of Unicode letters and marks, which numbers inside it do not end: `a1а` and `abc2а` with a Cyrillic `а` are each one word and refused. Every other character ends a word, a dot, a hyphen and an underscore included, so `a.\u{0430}.b` is three words of one script each and passes, as does a file name that joins an Ethiopic and a Latin word with an underscore, while `p\u{0430}ypal_login` is refused for its first word. For host names and dotted identifiers, select a writing-system pack, which refuses the Cyrillic letter in `label:latin-text`, or check domain names with IDNA and UTS #39. An intersection of the letters’ `Script_Extensions` passes if it contains a script after ignoring Common and Inherited. A word also passes if every letter with a concrete script can use a script from the same UTS #39 Highly Restrictive combination. The combinations are Latin + Han + Hiragana + Katakana, Latin + Han + Bopomofo, and Latin + Han + Hangul. This allows `Tシャツ`, `iPhone用` and `K팝`. Greek letters that look like no Latin letter count as Latin too, so technical text such as `5μs`, `Δt`, `3Ωm`, `2πr` and `λmax` passes. They are Γ Δ Θ Λ Ξ Π Σ Φ Ψ Ω δ ζ θ λ μ ξ π φ ψ: the Greek letters whose UTS #39 confusable skeleton matches no ASCII letter or digit and no Latin letter that UTS #39 identifier status allows, less κ, τ, χ, ω and ς, which resemble k, t, x, w and c in common fonts. Every other Greek letter still makes a mixed-script word, so `gοogle` with a Greek omicron is refused. `label` selects the rule; add it explicitly to `prose` and custom profiles where a lookalike word would deceive readers. [UTS #39 18.0.0 restriction levels](https://www.unicode.org/reports/tr39/tr39-34.html#Restriction_Level_Detection) · [UTS #39 confusables, version 18.0.0, from `latest/`](https://www.unicode.org/Public/security/latest/confusables.txt) · [`GREEK_WITHOUT_LATIN_LOOKALIKE` in words.rs](../src/matchers/words.rs)

A word also ends where a script written without spaces between words meets another script, so Thai with a Latin abbreviation, as in `ต้องwfhรับ`, and Chinese `α粒子` pass. These scripts are the ones most of whose letters have `Line_Break` SA, ID or CJ, such as Thai, Lao, Khmer, Myanmar, Han, Hiragana, Katakana and Yi. A run of such letters with letters of one script written with spaces directly on both sides is inserted into that script's word, not a boundary, so `g\u{101D}ogle` with U+101D MYANMAR LETTER WA is refused. So is an ordinary Thai word written between Latin words without spaces, as in `Facebookและline`. Between two scripts that the combinations above name, such as Hangul and Katakana, the combinations still decide, so `한カ` is refused. A word also ends at a letter of `Joining_Type` Join_Causing, such as U+0640 ARABIC TATWEEL, after a letter of a cursive script, so the Arabic prefix `لـ` can come before a name in any script. After any other letter it stays inside the word, so `p\u{0640}\u{0430}\u{0640}ypal` is refused. A Persian word whose final YEH is a Latin `i` is still one word and refused. [Line-break classes](../../bounded-unicode/tools/ucd-18.0.0/LineBreak.txt) · [Unicode joining types](../../bounded-unicode/tools/ucd-18.0.0/DerivedJoiningType.txt)

The rule does not catch a Thai, Lao, Khmer or Myanmar lookalike at the very start or end of a Latin word, such as `\u{101D}racle` for `oracle` or `hell\u{101D}` for `hello`, because there the script change is a word boundary. Only writing-system packs close this gap today, by refusing those scripts in a Latin field; UTS #39 confusable data could close it later.

## First-principles rules

Choose one action per rule: reject, repair or permit. A rule without an action permits. The repertoire is unrestricted unless you select packs. `build` returns a `BuildError` for an empty pack list, a repair requested for a rule without one, an out-of-range or inverted limit, and a rule or pack whose Cargo feature the build leaves out. [Length limits](#length-limits)

After bounding the input, the profile runs selected repairs in order from `cr` through `controls-except-lf`, `soft-hyphens`, `direction-marks`, `paste-debris`, `word-joiners`, `space-variants`, `ideographic-space`, `hyphen-variants`, `line-end-whitespace`, `outer-whitespace`, `repeated-spaces`, `latin-ligatures` and `apostrophe-variants`. This handles line endings and paste characters before line-end and outer trimming. The candidate guard then evaluates every rejected rule and the selected repertoire on that post-repair candidate before NFC; raw pre-repair input has no separate rule guard. In particular, `label` repairs each tab to a space with `controls-except-lf`, whose other matches the candidate guard refuses as a rejected rule's, and then `repeated-spaces` writes one space for each run that is left. `blank` evaluates the repaired candidate. Trimming three spaces produces an empty string, which does not match `blank`. For a required label, set a final minimum of one grapheme. Keep `blank` to refuse non-empty blank-looking values that meet the minimum. The output after NFC must pass every rule. [Pipeline and result](design.md)

At the check that fails, every match of every rejected rule is a violation, so overlapping rules each report their own matches at the same place: a tab at the end of a line counts once under `controls-except-lf` and once under `line-end-whitespace`. Rules that judge what a character is share a character only where [rule-overlaps.txt](../coverage/rule-overlaps.txt) gives the reason, so a `permit` or `repair` on one of them is not undone by another; a test fails on any other overlap. [Refusals](../spec/core-1.md#refusals)

Each rule's Location gives the range one match covers. A violation reports that range, and a rule that repairs edits the same range, with touching edits of one pass joined into one record. A violation found after repairs is mapped back to the original input, so it can come out as disjoint or covering ranges. Each example gives exactly that one violation, in UTF-8 bytes, when the rule alone is rejected with an unrestricted repertoire; the repertoire's example uses `latin-text`. [Repair records](../spec/core-1.md#repair-records) · [Provenance](../spec/core-1.md#provenance-and-surviving-spans)

CLDR is Unicode's Common Locale Data Repository. Its region and subdivision codes validate flag tag sequences.

<!-- BEGIN TABLE: first-principles-rules -->
- **`tag-payloads`**: Runs of Unicode tag scalars (U+E0020..=U+E007E) outside valid RGI flag tag sequences
  - **Location.** Each run of tag payload scalars, whole. For example, `"a\u{E0061}\u{E0062}"` at `[1,9)`.
  - **Data.** Unicode 18.0.0, Emoji 18.0
- **`emoji`**: Emoji sequences and emoji presentation scalars outside registered text-presentation pairs
  - **Location.** A whole grapheme cluster that joins listed elements with U+200D; otherwise each longest listed spelling. For example, `"a\u{1F469}\u{200D}\u{1F4BB}"` at `[1,12)`.
  - **Data.** Unicode 18.0.0, Emoji 18.0, CLDR 49
- **`direction-overrides`**: U+202D LEFT-TO-RIGHT OVERRIDE and U+202E RIGHT-TO-LEFT OVERRIDE
  - **Location.** Each matched scalar. For example, `"a\u{202E}b"` at `[1,4)`.
  - **Data.** Fixed scalar set
- **`direction-marks`**: U+200E LEFT-TO-RIGHT MARK, U+200F RIGHT-TO-LEFT MARK and U+061C ARABIC LETTER MARK, wherever they stand
  - **Location.** Each matched scalar. For example, `"a\u{200F}b"` at `[1,4)`.
  - **Repair.** Removes them
  - **Data.** Fixed scalar set
- **`invisibles`**: Format (Cf) and Default_Ignorable_Code_Point characters other than U+00AD, the direction marks and direction controls (Bidi_Control), tag payload scalars, unassigned code points, the prepended concatenation marks (Prepended_Concatenation_Mark, such as U+0600 ARABIC NUMBER SIGN) and a U+2060 between two visible characters or bracketing a thin space between them, outside allowed emoji (including one U+FE0E or U+FE0F ending a grapheme cluster after any Emoji character), registered variation, joining (including Bengali ra-phala and other documented joiners before a virama, a Persian suffix after a number, a joined form at a word's start or end, and Arabic and documented Indic ligature control), Hebrew meteg, canonical-order CGJ, the Mongolian vowel separator before a word-final A or E, Hangul compatibility jamo and Southeast Asian and Japanese word-break contexts; a repeated word break and a joiner before an Arabic vowel mark have match kinds of their own
  - **Location.** Each matched scalar. For example, `"a\u{200B}b"` at `[1,4)`.
  - **Data.** Unicode 18.0.0, Emoji 18.0, CLDR 49
- **`controls`**: All Unicode control scalars (General_Category=Cc), including tab, LF, and CR
  - **Location.** Each matched scalar. For example, `"a\tb"` at `[1,2)`.
  - **Data.** Unicode 18.0.0
- **`controls-except-tab-lf`**: Unicode control scalars (Cc) other than horizontal tab (U+0009), LF (U+000A), and CR paired in CRLF
  - **Location.** Each matched scalar. For example, `"a\rb"` at `[1,2)`.
  - **Data.** Unicode 18.0.0
- **`controls-except-lf`**: Unicode control scalars (Cc) other than line feed (U+000A), including tab and Ctrl+C
  - **Location.** Each matched scalar. For example, `"a\tb"` at `[1,2)`.
  - **Repair.** Replaces each tab with a space; other controls stay refused
  - **Data.** Unicode 18.0.0
- **`styled-alphanumerics`**: Letters and digits with compatibility tags <font>, <super>, <sub>, <circle>, or <square>, the Roman numerals U+2160 to U+217F, and the parenthesized, bracketed and punctuated letters and digits U+2474 to U+24B5, U+1F100 to U+1F10A and U+1F110 to U+1F12A, except the compatibility characters the writing-system packs admit as ordinary text: the superscript and subscript digits, as in m U+00B2 and CO U+2082, the ordinal and modifier letters of CLDR exemplars, such as U+1D49 in 1er, and U+00AA, U+00BA, U+2122 and U+2139
  - **Location.** Each matched scalar. For example, `"\u{1D400}b"` at `[0,4)`.
  - **Data.** Unicode 18.0.0
- **`width-forms`**: Scalars whose compatibility decomposition is tagged <wide> or <narrow>, except U+3000 IDEOGRAPHIC SPACE and U+FFA0 HALFWIDTH HANGUL FILLER, which shows nothing and is an invisible character
  - **Location.** Each matched scalar. For example, `"a\u{FF41}"` at `[1,4)`.
  - **Data.** Unicode 18.0.0
- **`private-use`**: Unicode Private_Use scalars (General_Category=Co)
  - **Location.** Each matched scalar. For example, `"a\u{E000}"` at `[1,4)`.
  - **Data.** Unicode 18.0.0
- **`unassigned`**: Unassigned scalars (General_Category=Cn), including Unicode noncharacters
  - **Location.** Each matched scalar. For example, `"a\u{0378}"` at `[1,3)`.
  - **Data.** Unicode 18.0.0
- **`object-replacements`**: Each U+FFFC OBJECT REPLACEMENT CHARACTER
  - **Location.** Each matched scalar. For example, `"a\u{FFFC}b"` at `[1,4)`.
  - **Data.** Fixed scalar
- **`replacement-characters`**: Each U+FFFD REPLACEMENT CHARACTER
  - **Location.** Each matched scalar. For example, `"a\u{FFFD}b"` at `[1,4)`.
  - **Data.** Fixed scalar
- **`non-nfc`**: Text segments that differ from their Unicode Normalization Form C (NFC) spelling
  - **Location.** Each normalization segment whose NFC differs, its unchanged edges included. For example, `"ae\u{0301}"` at `[1,4)`.
  - **Repair.** Rewrites each in Unicode's standard form (NFC)
  - **Data.** Unicode 18.0.0
- **`cr`**: Carriage return (U+000D) alone or paired with line feed as CRLF
  - **Location.** Each CRLF pair or lone CR. For example, `"a\r\nb"` at `[1,3)`.
  - **Repair.** Converts each to a line feed (LF)
  - **Data.** Fixed scalar set
- **`line-breaks`**: Hard line-break sequences (CRLF, LF, VT, FF, CR, U+0085 NEL, U+2028 LS, U+2029 PS)
  - **Location.** Each CRLF pair or other hard-break scalar. For example, `"a\r\nb"` at `[1,3)`.
  - **Data.** Fixed scalar set
- **`soft-hyphens`**: Each U+00AD SOFT HYPHEN
  - **Location.** Each matched scalar. For example, `"a\u{00AD}b"` at `[1,3)`.
  - **Repair.** Removes them
  - **Data.** Fixed scalar
- **`paste-debris`**: A byte-order mark (U+FEFF) that starts the text; word joiners (U+2060) outside word-joining context and not between two Hangul compatibility jamo; zero-width spaces (U+200B) outside Southeast Asian or Japanese kana word-break context, Hangul compatibility jamo separation, or a virama-to-letter boundary, and each after the first of a run in a word-break or jamo-separation context; and zero-width non-joiners (U+200C) beside a space, punctuation or an end of the text with no combining mark directly after them (except unresolved spellings); and each direction mark or soft hyphen that repeats the one before it, past U+200B and U+2060
  - **Location.** Each matched scalar. For example, `"a\u{200B}b"` at `[1,4)`.
  - **Repair.** Removes them
  - **Data.** Unicode 18.0.0
- **`space-variants`**: Non-breaking and typographical width spaces (U+00A0, U+2000..=U+200A, U+202F, U+205F), except a U+00A0 directly before a combining mark (General_Category M), which is the mark's base (The Unicode Standard, section 2.11.4)
  - **Location.** Each matched scalar. For example, `"a\u{00A0}b"` at `[1,3)`.
  - **Repair.** Replaces each with an ordinary space
  - **Data.** Unicode 18.0.0
- **`hyphen-variants`**: Unambiguous hyphen variants U+2010 HYPHEN and U+2011 NON-BREAKING HYPHEN
  - **Location.** Each matched scalar. For example, `"a\u{2010}b"` at `[1,4)`.
  - **Repair.** Replaces each with an ordinary hyphen (-)
  - **Data.** Fixed scalar set
- **`apostrophe-variants`**: U+00B4 ACUTE ACCENT, or U+1FFD GREEK OXIA (its NFC), where the next scalar is a letter (L*) and so is the nearest earlier scalar that is not a combining mark (M*); anywhere else the accent is itself and does not match
  - **Location.** Each matched scalar. For example, `"don\u{00B4}t"` at `[3,5)`.
  - **Repair.** Replaces each with U+2019 RIGHT SINGLE QUOTATION MARK
  - **Data.** Fixed scalar set; Unicode 18.0.0 General_Category
- **`nonstandard-separators`**: U+2028/U+2029, and Ogham U+1680 outside Ogham letter context
  - **Location.** Each matched scalar. For example, `"a\u{2028}b"` at `[1,4)`.
  - **Data.** Unicode 18.0.0
- **`ideographic-space`**: U+3000 IDEOGRAPHIC SPACE outside contiguous runs adjacent to CJK letters, listed punctuation, U+3007, or fullwidth ASCII forms (U+FF01..=U+FF5E)
  - **Location.** Each U+3000 of a run on its own. For example, `"a\u{3000}b"` at `[1,4)`.
  - **Repair.** Replaces each with an ordinary space
  - **Data.** Unicode 18.0.0
- **`line-end-whitespace`**: Horizontal space runs (U+0009 CHARACTER TABULATION and General_Category=Zs except U+1680 OGHAM SPACE MARK) immediately before a hard line break or at field end
  - **Location.** Each maximal run of horizontal spaces (TAB and Zs except U+1680) before a hard break or the end of the text. For example, `"a \t\nb"` at `[1,3)`.
  - **Repair.** Trims them
  - **Data.** Unicode 18.0.0
- **`outer-whitespace`**: Leading and trailing whitespace runs (TAB, LF, CR and General_Category=Zs except U+1680 OGHAM SPACE MARK) at the edges of a field
  - **Location.** The leading run and the trailing run; a text made solely of those characters is one run. For example, `"  a"` at `[0,2)`.
  - **Repair.** Trims them
  - **Data.** Unicode 18.0.0
- **`repeated-spaces`**: Runs of two or more consecutive horizontal whitespace characters
  - **Location.** Each maximal run of two or more horizontal whitespace scalars. For example, `"a  b"` at `[1,3)`.
  - **Repair.** Replaces each run with one space, or one U+3000 if it is all U+3000
  - **Data.** Unicode 18.0.0
- **`detached-marks`**: Combining marks (Mn, Mc, Me) and UAX #29 extenders other than format characters, without an allowed base or complete emoji/variation sequence; a mark on U+00A0 or U+25CC, which show a mark alone, has its base; U+200D between a base and its marks is passed over, and an emoji modifier (Emoji_Modifier, U+1F3FB to U+1F3FF) with no base stands as a symbol of its own, except directly after White_Space, whose grapheme cluster it extends
  - **Location.** From the first mark or extender with no base to the end of its run of marks and extenders. For example, `"\u{0301}\u{0302}a"` at `[0,4)`.
  - **Data.** Unicode 18.0.0, Emoji 18.0
- **`excessive-marks`**: Runs of seven or more consecutive combining marks (Mn, Mc, Me) in NFD
  - **Location.** The whole run of marks, from the scalar that holds its first mark to the end of the scalar that holds its last, so a precomposed letter whose decomposition starts the run is included. For example, `"a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}"` at `[1,15)`.
  - **Data.** Unicode 18.0.0
- **`blank`**: Nonempty candidates consisting solely of characters that display blank: White_Space, Default_Ignorable_Code_Point (the Hangul fillers among them) and the blank characters that are not spaces (U+2800, U+1D159, U+13441, U+13442); empty text does not match
  - **Location.** The whole text. For example, `" \u{3000}"` at `[0,4)`.
  - **Data.** Unicode 18.0.0
- **`blank-substitutes`**: The characters the Unicode Standard says display blank that are neither White_Space nor Default_Ignorable_Code_Point: U+2800 BRAILLE PATTERN BLANK, except in a run that a non-blank Braille pattern (U+2801..=U+28FF) touches on either side; U+1D159 MUSICAL SYMBOL NULL NOTEHEAD, except before a combining mark; and U+13441 and U+13442 EGYPTIAN HIEROGLYPH FULL BLANK and HALF BLANK, except in a run that an Egyptian hieroglyph touches on either side
  - **Location.** Each matched scalar. For example, `"a\u{2800}b"` at `[1,4)`.
  - **Data.** The Unicode Standard 18.0, sections 11.4.3, 21.1 and 21.2
- **`mixed-script-words`**: Letter-and-mark words, which numbers and transparent format characters (U+00AD, U+2060, U+200E, U+200F, U+061C) do not end and connector punctuation (General_Category Pc, such as U+005F) ends, combining incompatible writing systems outside UTS #39 Highly Restrictive mixes, where a word also ends at tatweel after a cursive letter and where a script written without spaces between words meets another script, unless its letters sit between letters of one other script; Greek letters with no Latin lookalike count as Latin too
  - **Location.** The whole word. For example, `"p\u{0430}ypal pay"` at `[0,7)`.
  - **Data.** Unicode 18.0.0
- **`latin-ligatures`**: U+FB00 LATIN SMALL LIGATURE FF through U+FB06 LATIN SMALL LIGATURE ST, the Latin ligatures of the Alphabetic Presentation Forms block
  - **Location.** Each matched scalar. For example, `"a\u{FB02}"` at `[1,4)`.
  - **Repair.** Writes each as its letters, as NFKD does
  - **Data.** Unicode 18.0.0 compatibility decompositions
- **`word-joiners`**: Each U+2060 WORD JOINER whose neighbours are both neither White_Space nor Default_Ignorable_Code_Point, the following one not a combining mark, except between two Hangul compatibility jamo; and both U+2060 of the complete bracket U+2060 U+2009 U+2060 between two such characters, which keeps a thin space from breaking on either side
  - **Location.** Each matched scalar. For example, `"a\u{2060}b"` at `[1,4)`.
  - **Repair.** Removes them
  - **Data.** Unicode 18.0.0
- **`source-controls`**: Unicode control scalars (Cc) other than horizontal tab (U+0009), LF (U+000A), CR paired in CRLF, and a form feed (U+000C) that is its line's only character, after the start of the text or a line feed and before a line feed, a CRLF or the end of the text
  - **Location.** Each matched scalar. For example, `"a\u{000C}b"` at `[1,2)`.
  - **Data.** Unicode 18.0.0
- **`direction-isolates`**: U+2066 LEFT-TO-RIGHT ISOLATE, U+2067 RIGHT-TO-LEFT ISOLATE, U+2068 FIRST STRONG ISOLATE and U+2069 POP DIRECTIONAL ISOLATE
  - **Location.** Each matched scalar. For example, `"a\u{2067}b"` at `[1,4)`.
  - **Data.** Fixed scalar set
- **`direction-embeddings`**: U+202A LEFT-TO-RIGHT EMBEDDING, U+202B RIGHT-TO-LEFT EMBEDDING and U+202C POP DIRECTIONAL FORMATTING, which closes an embedding or an override
  - **Location.** Each matched scalar. For example, `"a\u{202B}b"` at `[1,4)`.
  - **Data.** Fixed scalar set
- **`repertoire`**: Visible graphic scalars and combining sequences outside the selected repertoire; controls (Cc), White_Space and non-PCM format characters (Cf) are delegated to their rules when the policy contains a rule governing that class
  - **Location.** Each visible scalar outside the repertoire, with the marks attached to it; a combining sequence whose base the repertoire admits but no pack spells, from its base through its last mark; and a mark with no base, through its run of marks. For example, `"a\u{0430}"` at `[1,3)`.
  - **Data.** [Writing-system packs](#writing-system-packs)
<!-- END TABLE: first-principles-rules -->

## What an ID promises

A rule or pack ID names a definition: an algorithm with its parameters and fixed lists, applied to the edition's Unicode data. The same ID can therefore admit different characters under a later edition, and a result's behaviour is fixed only by its IDs, its edition and the evaluation semantics (`core`) together. Pin the edition with the IDs to keep a behaviour; a `tp1:` policy string does both. Editions and definitions stay installed for a published support period, and stored pins move to a newer edition only by being rebuilt and stored again. [Permanence](../spec/policy-string-1.md#permanence) · [Support and retirement](../spec/edition-manifest-1.md#support-and-retirement) · [Migration](../spec/edition-manifest-1.md#migration) · [Unicode input digests](../../bounded-unicode/tools/ucd-18.0.0/SHA256SUMS)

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

Unicode tag characters encode ASCII and usually stay invisible. A payload is a maximal run of U+E0020–U+E007E. `tag-payloads` refuses the run at its original byte range except in one context.

- A black flag U+1F3F4 immediately followed by an RGI flag tag payload and U+E007F CANCEL TAG (`RGI_Emoji_Tag_Sequence` in Emoji 18.0: `gbeng` for England, `gbsct` for Scotland and `gbwls` for Wales). Non-RGI CLDR subdivision and region tag sequences such as `usca` or `001` are refused because renderers display them as a black flag plus invisible tag characters. [Emoji sequences](../../bounded-unicode/tools/ucd-18.0.0/emoji-sequences.txt) · [Emoji Annex C](https://www.unicode.org/reports/tr51/tr51-31.html#valid-emoji-tag-sequences)
A payload after U+E0001 LANGUAGE TAG is refused like any other: Unicode deprecates language tags, and a well-formed tag such as `ja-JP` can spell hidden text as well as any other. [Unicode 18 §23.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

The language and cancellation markers themselves pass. So do controls that affect text direction or join letters, variation selectors that choose a glyph form, and other format characters such as zero-width break hints and byte-order marks. Use inspection when the supplied text is a fragment or deliberately quotes a bare payload. [Directional formatting](https://www.unicode.org/reports/tr9/tr9-52.html#Directional_Formatting_Characters) · [Special characters](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

## Emoji matching

`emoji` matches the Unicode repertoire recommended for general interchange (RGI, including the three RGI subdivision flag tag sequences for England, Scotland and Wales), registered emoji-presentation pairs, and multi-scalar minimally qualified or unqualified entries in the Emoji 18 test data. Both keycap spellings and standalone skin-tone or hair components from `Basic_Emoji` count. Plain digits, bare © and a lone regional indicator pass. [Emoji definitions](https://www.unicode.org/reports/tr51/tr51-31.html#Definitions) · [Emoji 18 spellings](../../bounded-unicode/tools/ucd-18.0.0/emoji-test.txt)

Matching is bounded by the grapheme cluster, the group of characters Unicode treats as one text unit. A cluster of recognized elements separated by U+200D ZERO WIDTH JOINER can match in full. Otherwise, the check takes the longest match starting at each position and skips both scalars of every registered text-presentation pair ending in U+FE0E. [Presentation pairs](../../bounded-unicode/tools/ucd-18.0.0/emoji-variation-sequences.txt) · [Grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)

`emoji` is reject-only (`BuildError::NoRepair(RuleId::EMOJI)` is returned if repair is requested). Matching stops at the first non-emoji scalar in a cluster such as an attached combining mark.

## Copy-paste repairs and spacing

Preserve line-breaking and spacing instructions in text that readers see. For search or comparison, derive a separate spelling when the application considers those distinctions equivalent. `prose` preserves typographic spaces, hyphen variants and soft hyphens. `label` folds the space and hyphen variants and removes soft hyphens for compact single-line display. [Destination results](../../destinations/README.md#no-break-spaces-and-hyphens-in-narrow-columns)

U+00AD SOFT HYPHEN marks a possible hyphenated break inside a word. It normally shows nothing when the word fits. Permit `soft-hyphens` to keep that instruction, repair it to remove the instruction, or reject it to refuse the alternative spelling, as `source` does. To keep soft hyphens while refusing other paste debris, reject `paste-debris` and `invisibles` and permit `soft-hyphens`. In Chromium, `Donaudampfschiff\u{00AD}fahrt` breaks at its soft hyphen in a 160-pixel column, with a hyphen, and overflows the column without it. [CSS Text Level 3, hyphenation](https://www.w3.org/TR/css-text-3/#hyphens-property)

`paste-debris` matches a U+FEFF byte-order mark that starts the text (the signature a paste brought along), U+2060 WORD JOINER beside a space, an edge of the text or another invisible character (except when separating Hangul compatibility jamo), and U+200B ZERO WIDTH SPACE outside a word break or a separation of Hangul compatibility jamo. A zero-width space marks a word break in Thai, Khmer, Lao and Myanmar, which write no spaces between words, so it stays directly between a Southeast Asian (`Thai`, `Khmr`, `Laoo`, `Mymr`) letter or mark and a following letter of those scripts; it also stays between two Japanese letters (Han, hiragana or katakana, at least one of them kana), and between two Hangul compatibility jamo, which it keeps apart as separate letters. Several in a row there still mark one break, so the repair keeps the first and deletes the rest: `\u{1780}\u{200B}\u{200B}\u{1781}` repairs to `\u{1780}\u{200B}\u{1781}`, where deleting both would join the two words. A run is read past the U+2060 it deletes, so `ก\u{2060}\u{200B}ข` repairs to `ก\u{200B}ข`. A soft hyphen is a neighbor like any letter: `prose` keeps the one in `ก\u{00AD}\u{200B}ข`, so the U+200B is no word break and `prose` repairs the text to `ก\u{00AD}ข`, while `label` removes the soft hyphen first and keeps the U+200B, giving `ก\u{200B}ข`. `source` repairs nothing, so it refuses the second U+200B of a run and says that one already marks the break. A U+FEFF anywhere else, a second one at the start included, is not deleted: until Unicode 3.2 it was the only zero-width no-break space, and a signature left where one file was joined onto another looks the same, so `invisibles` refuses it and says to use U+2060 WORD JOINER where the line must not break, or to remove an accidental signature. [The Unicode Standard 18.0, section 23.2.1, "Zero Width No-Break Space"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

`word-joiners` matches a U+2060 WORD JOINER between two visible characters, an author's request that the line not break there, as in `base\u{2060}+delta` or a dictionary's `a\u{205E}\u{2060}plomb`: neither neighbour is white space or default ignorable, and the one after it is no combining mark. It also matches both word joiners of the complete bracket U+2060 U+2009 U+2060 between two visible characters, which The Unicode Standard gives for keeping a thin space, which has no nonbreaking variant, from breaking on either side; both are judged on the text before any repair, so a repair keeps or removes the pair. `prose` keeps it, as it keeps the other line-break instructions; `label` removes it, since a compact single line has nowhere to break, and then replaces the thin space with a space; `source` refuses it. A word joiner beside another space, at an edge of the text, in a run or in an incomplete bracket is `paste-debris`'s. A horizontal bar (U+2015) bracketed the same way needs no exception, since it is visible: each word joiner already stands between two visible characters. [The Unicode Standard 18.0, section 23.2, Word Joiner](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

`paste-debris` also matches U+200C ZERO WIDTH NON-JOINER where the nearest character on either side is a space or punctuation, or the text ends, as after the Arabic comma in `،\u{200C} `, including one after a virama at the end of a word, which keyboards for the Indic scripts delete and which changes nothing there, unless it stands in a spelling whose purpose is unresolved, such as after a Malayalam chillu ([Invisibles and format characters](#invisibles-and-format-characters)); nor does it delete a U+200B between a virama and a letter of its script. It looks past combining marks, further non-joiners, U+2060, U+200B and the byte-order mark that starts the text, which it deletes in the same pass. There the non-joiner cannot change how letters join, and `invisibles` refuses it too. A non-joiner directly before a combining mark is never paste debris, even at the end of a word: a spelling can put it there on purpose, as a Hebrew meteg does, and deleting it would give the mark to another letter. Elsewhere it stays, and `invisibles` decides whether it passes. [Invisibles and format characters](#invisibles-and-format-characters)

`paste-debris` also keeps one of a run of the same direction mark or of soft hyphens, as in `\u{05E9}\u{200F}\u{200F} 5` or `ex\u{00AD}\u{00AD}ample`, looking past U+200B and U+2060 between them, which it deletes too: two identical direction marks set the same direction as one, since each is a strong character of its direction to the bidirectional algorithm, and two soft hyphens give one break opportunity, since no line breaks before a soft hyphen. A run of different direction marks, such as U+200F U+200E, which can end one direction and start the other, stays as written for the review to list. `label` refuses the mark that is left; `source` refuses every one. [UAX #9, resolving neutral and weak types](https://www.unicode.org/reports/tr9/tr9-52.html#Resolving_Neutral_Types) · [UAX #14, rule LB21](https://www.unicode.org/reports/tr14/tr14-57.html#LB21)

`space-variants` folds each U+00A0, U+2000–U+200A, U+202F and U+205F to U+0020 SPACE. `hyphen-variants` folds each U+2010 HYPHEN and U+2011 NON-BREAKING HYPHEN to `-`. Select them where the field can give up spacing widths and line-breaking behavior, as `label` does. U+00A0 NO-BREAK SPACE and U+2011 NON-BREAKING HYPHEN prevent a line break where they stand: in Chromium, folding them let the quantity `10\u{00A0}000` split across lines at 6 of 16 column widths and the name `Jean\u{2011}Pierre` at 11. Unicode gives U+202F NARROW NO-BREAK SPACE the same no-break line-breaking class (GL); it was not measured. A U+00A0 directly before a combining mark stays: it is the mark's base, on which The Unicode Standard shows a mark alone, as in a commit subject that names a Telugu vowel sign, so `outer-whitespace` and `repeated-spaces` leave it too, and `detached-marks` passes the mark. [Unicode 18.0.0 line-break classes](../../bounded-unicode/tools/ucd-18.0.0/LineBreak.txt) · [The Unicode Standard 18.0, section 2.11.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-2/)

`ideographic-space` matches U+3000 IDEOGRAPHIC SPACE where no Chinese, Japanese or Korean letter, listed punctuation, U+3007 or fullwidth form stands beside its run, so it keeps its full width between a family and a given name. A Japanese input method types it for the space bar, so it also appears between Latin words, as in `John\u{3000}Smith`, which `label` repairs to `John Smith` and `prose` and `source` refuse. A Japanese forum field whose writers put it beside Latin words permits it, as `prose:any:ideographic-space=permit`, which still refuses U+2028, U+2029 and the Ogham space; in code it breaks a command a reader copies, so a field of code keeps refusing it. [What field policies do to real values](evidence/corpus/fields.md)

`apostrophe-variants` replaces U+00B4 ACUTE ACCENT with U+2019 RIGHT SINGLE QUOTATION MARK where it stands between two letters, as in `don\u{00B4}t` or `l\u{00B4}homme`: the accent key of Spanish, German and French keyboards types it there for an apostrophe. The letter before it is the nearest character that is not a combining mark, so `e\u{0301}\u{00B4}s` matches as `\u{00E9}\u{00B4}s` does, and the character after it must be a letter itself. U+1FFD GREEK OXIA counts as U+00B4, which NFC makes it. Elsewhere the accent stands for itself, as in linguistics and keyboard documentation, and the rule leaves it: at a word start, after a space, alone or before a combining mark. In the dev and devtest sentences of FLORES-200 it is the apostrophe of Aymara (409 of 410 accents stand between letters), Kirundi (170 of 172), Chokwe (24 of 26), Guarani, Quechua and Papiamento; in Yoruba, where it is mistyped for a tone mark after a vowel, 1 of 18 stands between letters. `label` repairs it, as it repairs the space and hyphen variants. `prose` does not: it keeps what the writer typed when nothing refuses it, as it keeps U+2010 and ligatures, and the accent passes every preset with any writing system. A writing-system pack refuses U+00B4 wherever it stands, so with `prose:latin-text` the refusal suggests `--repair apostrophe-variants`. The backtick and U+02BC MODIFIER LETTER APOSTROPHE, a letter in Ukrainian and Hawaiian, are outside the rule. [Field notes: a typed accent is not a tone mark](../../docs/field-notes.md#a-typed-accent-is-not-a-tone-mark)

Horizontal whitespace is Unicode `White_Space` excluding LF, VT, FF, CR, U+0085, U+2028 and U+2029. It includes tabs and U+3000 IDEOGRAPHIC SPACE. [Unicode 18.0.0 `White_Space`](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt)

`line-end-whitespace` matches each run of horizontal spaces (U+0009 CHARACTER TABULATION and `General_Category=Zs` except U+1680 OGHAM SPACE MARK) immediately before a hard line break or at the end of the field; controls and separators (U+000B, U+000C, U+0085, U+1680, U+2028 and U+2029) stay for their own rules. Repair suits renderers that show each line break as a break and discard the whitespace before it, such as plain text. It preserves leading indentation such as Japanese U+3000 paragraph indents. Normal HTML flow renders a line break as a space and keeps U+3000 and U+00A0, so there repair narrows a visible gap. In CommonMark bodies, permit `line-end-whitespace`. Two or more spaces before a line ending can make a hard line break. Let the parser decide whether they do. Refusing trailing spaces also refuses valid posts whose single trailing space has no effect on the rendered paragraph. [CommonMark 0.31.2 hard line breaks](https://spec.commonmark.org/0.31.2/#hard-line-breaks) · [Markdown results](../../destinations/README.md#markdown-posts-and-plain-text)

`outer-whitespace` suits single-line labels. It matches leading and trailing runs of edge whitespace (U+0009 CHARACTER TABULATION, U+000A LINE FEED, U+000D CARRIAGE RETURN and `General_Category=Zs` except U+1680 OGHAM SPACE MARK). Controls and separators at the edges (U+000B, U+000C, U+0085, U+1680, U+2028 and U+2029) are left for their own rules to refuse. A field made solely of those characters has one match.

`repeated-spaces` matches runs of two or more horizontal whitespace characters, including mixed runs such as `" \u{3000}"`. Its repair writes one space for the run, or one U+3000 for a run of ideographic spaces alone, which keeps a Japanese writer's full-width spacing: a one-line display shows any run as one space, so one space is what the reader saw. `label` repairs it; a field that keeps the writer's exact spacing, such as a legal name, refuses it. In email subjects, 31 per thousand had a run, from report generators and typing slips. `label` also writes one space for each tab, with `controls-except-lf`, which repairs tabs and still refuses the other control characters, so a tab between a product and its version becomes a space. [What field policies do to real values](evidence/corpus/fields.md)

Each whitespace rule assumes a renderer, and is wrong for a destination that renders differently:

- **`line-end-whitespace`**
  - **Assumes the destination.** Shows each line break as a break and drops the whitespace before it, as plain text does
  - **Wrong for.** CommonMark, where two or more spaces before a line ending make a hard line break; an email signature, whose separator line is `-- ` with its trailing space; fixed-width text whose trailing spaces are data
- **`outer-whitespace`**
  - **Assumes the destination.** Drops whitespace around a single-line value, as compact labels and HTML inline text do
  - **Wrong for.** A field whose leading spaces are indentation, such as a code snippet, or a file, whose final line feed is a file convention rather than part of a field
- **`repeated-spaces`**
  - **Assumes the destination.** Shows a run of spaces as one space, as default HTML does
  - **Wrong for.** Preformatted text, aligned columns and source code

`source` runs none of the three: source files keep their layout. In a CommonMark body permit `line-end-whitespace`, as the configuration for it does, and let the parser decide. [Configurations](destinations.md#configurations)

A repair gives `ChangesGraphemeSegmentation` if it changes grapheme boundaries outside the repaired span. This can happen when deleting the zero-width space from `e\u{200B}\u{0301}` or attempting to trim the space with an attached accent in `"a \u{0301}\n"`. Deleting a character that extends the cluster before it, such as U+200C before a space, ends that cluster at the deletion and is not a conflict, and neither is a repair that moves a U+200C into the cluster before it, as `label` does when it writes a space for a tab or removes a soft hyphen before one: the non-joiner acts on the characters on either side of it, and the next repairs and the check judge it where it lands. The conflict gives the original byte ranges involved. [Boundaries and structural checks](../spec/core-1.md#boundaries-and-structural-checks)

### Hidden channels in whitespace

Limiting hidden choices requires field limits and a profile that rules out spellings the target renderer shows identically. Which choices each preset leaves, how they render and what closing each would refuse are measured in [What can still look identical after a text check](residual-choices.md). Default HTML collapses tabs and repeated spaces and can render a line break as a space. Match the controls rule and whitespace profile to the field's whitespace rendering (`controls-except-lf` refuses TAB, while `controls-except-tab-lf` allows it). `prose` keeps the typographic spaces, hyphens and soft hyphens, with any repertoire, so each space can take several spellings that look alike; a field that needs the bound also repairs `space-variants`, `hyphen-variants` and `soft-hyphens`, as `label` does. `ideographic-space` admits contiguous runs of U+3000 adjacent to a CJK script letter (`Hani`, `Hira`, `Kana`, `Hang`, `Bopo`), listed CJK punctuation, U+3007, or a fullwidth ASCII form (U+FF01..=U+FF5E) (including Japanese paragraph double-indents such as `\u{3000}\u{3000}日` and legal designations such as `\u{FF23}\u{3000}\u{FF12}`) while refusing U+3000 runs without an East Asian neighbor (`"\u{3000}\u{3000}"` or `"  \u{3000}\u{3000}abc"`). This keeps the alternate space spelling from carrying hidden information between Latin words. [CSS white-space processing](https://www.w3.org/TR/2016/WD-CSS22-20160412/text.html#white-space-model)

## Bidirectional controls

Three rules refuse the characters that set the reading direction of the text after them, one for each kind a field may treat differently. `direction-overrides` matches U+202D and U+202E, which force everything after them into one direction, letters included, so `\u{202E}txt.exe` shows as `exe.txt`. `direction-isolates` matches U+2066 to U+2069, which set a span apart with its own direction; a program that formats a message adds them around a value, so stored text needs none. `direction-embeddings` matches U+202A, U+202B and U+202C POP DIRECTIONAL FORMATTING, the older way to give a span a direction, which Hebrew, Arabic and Kurdish translations still put around placeholders. All three presets refuse all three. Arabic and Hebrew letters pass, and the direction marks have a rule of their own.

U+202C ends the embedding or override opened last in its paragraph, and it belongs to `direction-embeddings`: it can only end what an earlier character of the same paragraph opened, and an override's opener stays refused under its own rule, so a field or path line that permits embeddings admits no override.

An embedding alone still makes code read differently from how it runs, so `source` and `label` keep refusing it. The Trojan Source paper's early return uses one isolate, U+2067, and its commenting-out attack an override and isolates, but at the end of a line an embedding acts as an isolate does: with U+202B in place of the paper's U+2067, `''' then \u{202B}''' ;return` shows as `''' then return; '''`, and `x = \u{202B}1 - 2\u{202C};` shows as `x = 2 - 1;`, in the reordering of the `unicode-bidi` 0.3.18 crate. For translations kept with embeddings, a path line in the repository's `.text-policy` permits `direction-embeddings` for those files alone. [Trojan Source, sections 3 and 4](https://arxiv.org/abs/2111.00169) · [UAX #9, explicit directional formatting](https://www.unicode.org/reports/tr9/tr9-52.html#Explicit_Directional_Embeddings) · [Accommodate what an existing repository holds](recipes.md#accommodate-what-an-existing-repository-holds) · [Unicode property list](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt)

## Direction marks

U+200E LEFT-TO-RIGHT MARK, U+200F RIGHT-TO-LEFT MARK and U+061C ARABIC LETTER MARK are invisible characters with the direction of a letter. A name-final mark keeps a right-to-left name from pulling punctuation or digits after it into its own direction, and 3 of the 155 hand-made names in the test battery end with one. Inside a value a mark can reorder what is shown: in a right-to-left context, `<Arabic word> photo.png\u{200F}x.exe` displays as `x.exe photo.png`, so its visible end is not its real one. At the start of a text a mark can set the direction of the whole paragraph in a viewer, so a source file's first line reads in another order.

`direction-marks` matches every mark, wherever it stands, and its repair removes it. `label` rejects it: a label is shown beside other text, punctuation, icons and numbers whose direction the field does not know, and there a mark decides the reading order, so removing it can change what readers see. Of the 409,836 FLORES-200 sentences, 67 contain a direction mark; deleting the marks would accept 66 of them, and `label` refuses them instead, saying that the mark controls reading order. A field that sets each name's direction itself and wants marks gone can choose the repair, `label:any:direction-marks=repair`: a Hebrew or Persian name with a final mark is then accepted without it, and the file name above as `<Arabic word> photo.pngx.exe`, in the order it is stored. `source` rejects it, since a reviewer cannot see one. `prose` leaves it out: right-to-left prose uses marks anywhere. For a Hebrew or Arabic string literal in source text, permit the rule: `source:any:direction-marks=permit`. A field that must refuse every mark, at the edges too, rejects `direction-marks`. [Unicode bidirectional algorithm, implicit directional marks](https://www.unicode.org/reports/tr9/tr9-52.html#Implicit_Directional_Marks)

## Invisibles and format characters

`invisibles` refuses characters in the Unicode format category (`General_Category=Cf`) or with the `Default_Ignorable_Code_Point` property, except in the contexts below. Examples include zero-width space, byte-order marks and combining grapheme joiner. U+00AD SOFT HYPHEN has its own rule: to refuse it along with other invisible formatting characters, reject both `soft-hyphens` and `invisibles`. The direction marks U+200E, U+200F and U+061C have theirs, `direction-marks`, the direction controls theirs, tag payload scalars `tag-payloads` and unassigned default-ignorable code points `unassigned`. The format category also covers the prepended concatenation marks (`Prepended_Concatenation_Mark`), visible signs that span the digits or letters after them, such as U+0600 ARABIC NUMBER SIGN, U+06DD ARABIC END OF AYAH and U+070F SYRIAC ABBREVIATION MARK; Unicode shows the Arabic number signs even with no digit after them, so `invisibles` passes all thirteen, as the review, inspection and the cleaning's `unexpected-invisibles` do. [The Unicode Standard 18.0, sections 9.2 and 9.3](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) [Unicode character data](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) · [Derived properties](../../bounded-unicode/tools/ucd-18.0.0/DerivedCoreProperties.txt) The contexts below, each with a legitimate example, a near miss, its source and how often it occurs, are tabled by writing system in [Invisible characters that writing systems need](legitimate-invisibles.md).

- Listed Emoji 18 spellings, registered emoji variation pairs (`U+FE0F`, such as `U+203C U+FE0F`), registered text-presentation pairs (`U+FE0E`), and valid flag tag sequences must each cover the whole grapheme cluster to qualify. Sanctioned two-scalar non-emoji variation sequences from [StandardizedVariants.txt](../../bounded-unicode/tools/ucd-18.0.0/StandardizedVariants.txt) (such as `U+0030 U+FE00`, `U+2018 U+FE00`, and `U+1820 U+180B`) and [IVD_Sequences.txt](../../bounded-unicode/tools/ucd-18.0.0/IVD_Sequences.txt) (such as `U+3402 U+E0100`) also pass `invisibles` and `detached-marks` under unrestricted repertoires when the variation selector immediately follows its registered base scalar without intervening marks or chained selectors; restricted packs (`latin-text`, `east-asian-text`, and siblings) still admit only pack-defined spellings. One U+FE0E or U+FE0F directly after any character with the `Emoji` property passes as well, registered or not, when it ends the grapheme cluster: keyboards and emoji pickers add U+FE0F after emoji that have no registered pair, as in U+1F99C PARROT U+FE0F, and one selector after an emoji carries at most the bit described under the known limit below. The check still refuses bare selectors, selectors after other unregistered bases, every selector of a run, unlisted emoji chains, and language tags; `tag-payloads` refuses the hidden text after a tag. [Emoji test data](../../bounded-unicode/tools/ucd-18.0.0/emoji-test.txt) · [Variation pairs](../../bounded-unicode/tools/ucd-18.0.0/emoji-variation-sequences.txt) · [Emoji property](../../bounded-unicode/tools/ucd-18.0.0/emoji-data.txt) · [Flag criteria](#hidden-tag-payloads)
- U+200C ZERO WIDTH NON-JOINER (ZWNJ) and U+200D ZERO WIDTH JOINER (ZWJ) pass immediately after a character with `Canonical_Combining_Class=Virama` (9). Virama marks suppress an implicit vowel. ZWNJ also passes between two letters that share a cursive script, whatever their joining types, looking past combining marks such as Arabic vowel marks on either side. A cursive script has a letter of `Joining_Type` Dual, Left or Right, as Arabic, Syriac, N'Ko and Mongolian do. For example, Persian `می\u{200C}خواهم` and the plural `کار\u{200C}ها` pass, although REH never joins the letter after it. Persian writes a suffix apart from a number the same way, so ZWNJ also passes after an Arabic-Indic or Extended Arabic-Indic digit before a letter of the Arabic script, as in `۱۲\u{200C}ماه`; digits never join, so there it changes no shape. ZWNJ inside the Latin `pay\u{200C}pal`, between letters of different scripts, after an ASCII digit or inside an emoji or tag sequence is refused. ZWNJ beside a space, punctuation or an end of the text cannot affect shaping and is refused, even after a virama, as other paste debris is; `paste-debris` deletes it first when the field repairs that rule. A ZWNJ directly before a combining mark is never paste debris; it passes only where a context below explains it, and is refused otherwise. U+200B ZERO WIDTH SPACE passes at a word break: directly between a preceding Southeast Asian (`Thai`, `Khmr`, `Laoo`, `Mymr`) letter or mark and a following letter from those scripts, or between two Japanese letters, Han, hiragana or katakana, at least one of them kana, as in `\u{65E5}\u{672C}\u{8A9E}\u{200B}\u{306E}`. It skips U+2060 and U+FEFF on both sides, though those two scalars themselves are still refused unless `paste-debris` deletes them. Of a run there, the first passes and each later one is refused as a repeated word break. Between two Han ideographs, as in Chinese, it marks no break a reader can tell and is refused. U+200B and U+2060 also pass directly between two Hangul compatibility jamo (U+3131 to U+318E), which they keep apart as separate letters, as in `\u{3131}\u{200B}\u{314F}`; all three presets keep them. [The Unicode Standard 18.0, section 23.2, "Zero Width Space"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) · [section 18.6, Table 18-11](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-18/) A soft hyphen beside it is a neighbor like any other character, so `ก\u{00AD}\u{200B}ข` refuses the U+200B unless `soft-hyphens` removes the soft hyphen first. [RFC 5892, Appendix A.1 and A.2](https://www.rfc-editor.org/rfc/rfc5892.html#appendix-A.1) · [Persian suffixes, The Unicode Standard 18.0, section 9.2, "The Non-joiner and the Joiner"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/)
- Bengali writes ra-phala as RA, ZWJ, VIRAMA, YA, so that the RA keeps its form instead of becoming a reph, and the joiner may stand before the virama after any consonant. So ZWJ passes between a Bengali letter and U+09CD BENGALI SIGN VIRAMA, as in `র\u{200D}্যাব`; `detached-marks` passes over the joiner, so the virama belongs to the letter before it. Elsewhere in Bengali a ZWJ is refused, as in `র\u{200D}য`. [The Unicode Standard 18.0, section 12.2, "Interaction of Repha and Ya-phalaa"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/)
- Other scripts document a joiner between a consonant and the virama, before a consonant of the same script, for one form of the cluster each, and it passes there: RA ZWJ VIRAMA keeps RA whole and reduces the next consonant in Devanagari, Telugu and Kannada, as in `\u{0930}\u{200D}\u{094D}\u{092F}`; ZWJ before the virama after any consonant gives a final half-form in Oriya and a touching conjunct in Sinhala; in Malayalam, ZWJ asks for the traditional ligature and ZWNJ for the reformed open form. The same joiner after another consonant, or with no consonant after the virama, is refused. [The Unicode Standard 18.0, sections 12.1, 12.7, 12.8 and 12.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) · [Section 13.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/)
- A ZWJ requests and a ZWNJ blocks a ligature the sources list, and passes there: a Bengali consonant and vowel sign of Table 12-15, such as `\u{0997}\u{200D}\u{09C1}`; the Oriya om, U+0B13 with U+0B01; and a ZWNJ after the Bengali jihvamuliya or upadhmaniya before a consonant, for the linear form. Marathi writes the vowel of English "apple" as A ZWJ CANDRA E, `\u{0905}\u{200D}\u{0945}`, which a Government of India contribution to Unicode documents and real Marathi text uses; new text has U+0972 DEVANAGARI LETTER CANDRA A, and the presets keep both spellings as written. A joiner between other pairs is refused, as in `\u{0905}\u{200D}\u{0947}`. [The Unicode Standard 18.0, sections 12.1, 12.2 and 12.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) · [L2/07-255, Marathi examples](https://www.unicode.org/L2/L2007/07255-remarks-zwj-zwnj.pdf#page=12)
- A ZWJ after a letter of `Joining_Type` Dual shows that letter's joined form without a neighbor, as Persian abbreviations do, as in `ک\u{200D}`. It passes at the end of a word: before a space, punctuation or the end of the text. At the start of a word, before an Arabic letter that joins on its right (Dual or Right), it shows that letter's final or medial form, as in `\u{200D}\u{063A}\u{200D}` for the medial ghain of Figure 23-2. After an Arabic letter that joins on both sides, ZWJ ZWNJ before an Arabic letter shows the first letter joined and the second alone, and ZWJ ZWNJ ZWJ before one that joins on its right shows both joined without a ligature; a single ZWJ there means the same as ZWJ ZWNJ ZWJ, for backward compatibility, so it passes too, as in `\u{0628}\u{200D}\u{0633}` or LAM ZWJ ALEF without the lam-alef ligature. After a letter that joins on its right only, or before one that does not join, it is refused, as in `\u{062F}\u{200D}\u{0645}` or `\u{0647}\u{200D}\u{0621}`. The same joiners for Latin ligatures, as in `f\u{200D}i` or `Auf\u{200C}lage`, are refused on purpose: in Latin words they are invisible insertions far more often than typesetting. [The Unicode Standard 18.0, section 23.2, "Cursive Connection"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) · [Arabic and Persian layout requirements, joining enforcement](https://www.w3.org/TR/alreq/#h_joining_enforcement) · [Unicode joining types](../../bounded-unicode/tools/ucd-18.0.0/DerivedJoiningType.txt)

- U+180E MONGOLIAN VOWEL SEPARATOR passes between a Hudum letter, optionally followed by a free variation selector, and a U+1820 A or U+1821 E that ends the word, before a space, punctuation or the end of the text. There it separates the final vowel, a lexical difference: qana `\u{182C}\u{1820}\u{1828}\u{180E}\u{1820}` is the wall of a tent, and without the separator the outer casing of a vein. Doubled, after a Todo, Manchu or Latin letter, or before an A that does not end the word, it is refused. Since Unicode 16.0 it also stands before a separated suffix, such as the dative -dur, but The Unicode Standard names no suffix, so no rule can tell a suffix from any other word after it, and it is refused there too. [The Unicode Standard 18.0, section 13.5, "Special Shaping for Separated Vowels"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/#G27934) · ["Special Shaping for Separated Suffixes"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/#G45731)
- A ZWJ or ZWNJ between a Hebrew point and U+05BD HEBREW POINT METEG places the meteg beside that point, as in `\u{05D0}\u{05B2}\u{200C}\u{05BD}`, which puts it to the left of the hataf patah. [The Unicode Standard 18.0, section 9.1, "Meteg"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/)
- U+034F COMBINING GRAPHEME JOINER passes between two combining marks whose canonical combining classes, both above zero, descend, where it keeps them in the order written instead of the one NFC would give: in `\u{05DC}\u{05B7}\u{034F}\u{05B4}\u{05DD}`, the patah before the hiriq of Yerushalaim, and in a Latin ligature tie under an acute, `t\u{0361}\u{034F}\u{0301}s`. Elsewhere, as in the collation-only `c\u{034F}h`, it is refused. [The Unicode Standard 18.0, section 23.2, "Combining Grapheme Joiner"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)
- Some spellings that real text uses have no source that says what their joiner does, so their purpose is unresolved, and every preset refuses them, never deletes them as paste debris: a ZWJ and a ZWNJ together after a virama, as one finding; a ZWNJ after a Malayalam chillu; a U+200B between a virama and a letter of its script, as in Telugu `\u{0C38}\u{0C4D}\u{200B}\u{0C32}\u{0C4B}`, where deleting it would join the two consonants; a ZWNJ after an Ol Chiki letter; and one or more ZWNJ after a Sinhala vowel sign. Each refusal names the spelling, review calls it `unresolved-spelling`, and suggested cleaning leaves it for a person. A ZWNJ after a virama before a consonant, inside a word, still passes. [Invisible characters that writing systems need](legitimate-invisibles.md#indic-and-southeast-asian)
- An Arabic vowel mark belongs before a joiner, not after it: in that order its display is undefined. So a ZWNJ or ZWJ after an Arabic letter that joins, directly before an Arabic-script combining mark, is refused with that explanation, as in `\u{0645}\u{06CC}\u{200C}\u{064E}\u{062E}\u{0648}`, wherever else it stands. Nothing reorders it, since where the mark belongs is the writer's choice, and a mark after a joiner in another script, such as a Hebrew meteg, is not covered by this. [The Unicode Standard 18.0, section 9.2, "Joiners"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/)

Reject `emoji` if the field also refuses emoji.

### What invisibles leaves to other rules

`invisibles` is not every character that shows nothing. Soft hyphens, word joiners between two characters, direction marks, the line and paragraph separators, blank characters that are not spaces, object placeholders, unassigned and private-use characters, the space variants and the prepended concatenation marks have rules of their own or none, so a field that must refuse them all selects those rules too, as `source` does. [What each preset leaves alone](#what-each-preset-leaves-alone) gives what each preset does with each.

A variation selector after its registered base, as in U+263A U+FE0E, and one U+FE0E or U+FE0F after any emoji pass every preset, since each such pair is a legitimate spelling. That is a known limit: a run of characters that each take a registered variation selector, such as `☺` with U+FE0E or U+FE0F after each, or a run of emoji each with or without a selector, can carry about one hidden bit per character, and no rule refuses it, since every pair alone is correct. Rejecting `emoji` refuses the emoji-presentation pairs but leaves the plain and text-presentation spellings, so it narrows the channel without closing it; a writing-system pack closes it, because no pack admits those symbols. [Registered variation pairs](../../bounded-unicode/tools/ucd-18.0.0/emoji-variation-sequences.txt)

## Control characters

`controls` refuses every scalar in Unicode category `Cc`, including TAB, LF, CR, DEL and the C1 controls. Use `controls-except-tab-lf` when the field needs tabs and line breaks. It allows TAB and LF, plus CR immediately before LF. A lone CR is refused at its own byte range, since a terminal prints the text after it over the start of its line. `source-controls` refuses the same controls but passes a form feed (U+000C) that is the only character of its line, between the start of the text or a line feed and a line feed, a CRLF or the end of the text: the page break the GNU coding standards ask for between the sections of a program, and which the LGPL texts use. A form feed with indentation, a trailing space, a second form feed or text on its line is refused. `source` rejects `source-controls`, so source files keep LF or CRLF line endings, tabs and page breaks. It refuses escape, backspace, NUL, DEL and the C1 controls, which terminals treat as commands. [GNU Coding Standards, formatting](https://www.gnu.org/prep/standards/html_node/Formatting.html) [Unicode character data](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt)

Use `cr` with `controls-except-tab-lf` to require LF line endings. Repairing `cr` converts CR and CRLF before the control rule checks the candidate.

`prose` rejects `controls-except-tab-lf`: tabs indent ChangeLog entries in commit messages and lay out tables and quoted text in email, so refusing them refused 27% of email bodies and 8% of commit messages in a real-data sample. `label` repairs `controls-except-lf`, whose repair writes one space for each tab, as a one-line display shows it, and leaves every other control character refused at the candidate check, where a rejected rule refuses. [What field policies do to real values](evidence/corpus/fields.md)

## Styled alphanumerics

`styled-alphanumerics` refuses a scalar if its Unicode compatibility decomposition has a `<font>`, `<super>`, `<sub>`, `<circle>` or `<square>` tag and contains a letter or decimal digit, and the Roman numerals U+2160 to U+217F, whose tag is `<compat>`: U+2167 ROMAN NUMERAL EIGHT reads as the letters VIII but compares as one other character. It also refuses the `<compat>` forms that enclose or punctuate a letter or digit, as the circled ones do: the parenthesized and full-stop digits and parenthesized letters U+2474 to U+24B5, the digits with a full stop or comma U+1F100 to U+1F10A and the parenthesized and bracketed capitals U+1F110 to U+1F12A, so U+249C reads as (a) and U+2488 as 1. but neither compares as those characters. The other `<compat>` characters with a letter or digit in their decomposition stay outside the rule: the Thai SARA AM, the Lao vowel AM and letters HO NO and HO MO and the Armenian ligature ECH YIWN are ordinary spelling, and the micro, Celsius and numero signs, the Kangxi radicals and the CJK telegraph symbols are measurements and East Asian text. Of the 561 such characters in Unicode 18, the rule matches 136; refusing them all would refuse 3,714 FLORES-200 sentences, of 409,836, that `label` accepts, most of them ordinary Thai, Lao and Armenian, and none contains one of the 136. Findings give the scalar and tag. This catches spellings such as 𝐀 and ①. A name with a regnal number, such as Henry VIII, passes when it is written with letters. The compatibility characters the writing-system packs admit as ordinary text are allowed: the ordinals ª and º, trademark ™, information sign ℹ, the superscript and subscript digits, as in `m\u{00B2}`, `km\u{00B3}` and `CO\u{2082}`, and the ordinal and modifier letters of CLDR's exemplars, such as the French `1\u{1D49}\u{02B3}` and Tamazight `g\u{02B7}`. The Unicode Standard calls superscript digits "common legacy practice when referring to units of area and volume in general texts", and CLDR writes its unit symbols with them; no rule can tell `2\u{00B2}` from a unit, so the rule passes every superscript digit. The `nfkc` transform still folds them all. [The Unicode Standard 18.0, section 22.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-22/) `label` selects it; `prose` does not, because mathematics, units and phonetic text use these characters. Add it to prose fields that can give them up. `source` does not select it either, so a mathematical bold small a (U+1D41A) passes in source; Python reads identifiers in NFKC, so there it names the same variable as `a` while a reviewer sees two names. Add `styled-alphanumerics` to `source` to catch styled letters in Python source; to catch every PEP 3131 alias (including fullwidth letters, ligatures, U+017F, U+212A and non-NFC spellings), compare identifiers in NFKC. [Unicode character data](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) · [PEP 3131, identifier normalization](https://peps.python.org/pep-3131/)

## Width forms

`width-forms` matches the scalars whose compatibility decomposition Unicode tags `<wide>` or `<narrow>`: the fullwidth forms of ASCII, the halfwidth katakana and Hangul, and the fullwidth and halfwidth symbols, 225 scalars in Unicode 18. U+3000 IDEOGRAPHIC SPACE is `<wide>` too, but every Japanese name field uses it between family and given name, and `ideographic-space` already judges it beside non-CJK words, so this rule leaves it out.

The rule is reject-only and no preset selects it: fullwidth digits, Latin letters, punctuation and halfwidth katakana are everyday Japanese and Chinese writing. Reject it in identifier-like fields, where `ＳＯＮＹ` and `SONY` must not be two names; to compare names, derive an NFKC key instead. Folding the forms is a separate, explicit transformation with a preview, never a silent repair. [Unicode compatibility decompositions](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt)

The vertical and small presentation forms of punctuation, such as U+FE35 PRESENTATION FORM FOR VERTICAL LEFT PARENTHESIS and U+FE50 SMALL COMMA, each have one `<vertical>` or `<small>` mapping to ordinary punctuation. No rule matches them and no pack admits them, so a field with a writing-system pack refuses them, and the refusal suggests `text-inspect clean --fold-width`, which turns them into that punctuation. `east-asian-text` does not repair them: a pack chooses characters and carries no rule actions, so a pack that repaired would be a new kind of setting, and a repairing rule of its own would change what an unrestricted `label` accepts today, which nobody has asked for. [Clean text before admission](cleaning.md#operations)

## Latin ligatures

`latin-ligatures` matches the seven Latin ligatures of the Alphabetic Presentation Forms block, U+FB00 LATIN SMALL LIGATURE FF through U+FB06 LATIN SMALL LIGATURE ST. A ligature reads the same as its letters but compares and searches as different text, so a name pasted from a PDF as U+FB02 `ow` is not the name `flow`. The repair writes each as the letters of its full compatibility decomposition, as NFKD does: ff, fi, fl, ffi, ffl, st and st. `label` repairs it, as it repairs the space and hyphen variants; `prose` and `source` keep ligatures, and the review notes them as compatibility characters. Other compatibility characters, such as U+0133 LATIN SMALL LIGATURE IJ, are outside the rule. [Unicode compatibility decompositions](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) · [Generator](../tools/generate_policy.py)

## Object placeholders

`object-replacements` matches U+FFFC OBJECT REPLACEMENT CHARACTER, which a rich-text editor puts where an image or other embedded object stood. Copied as plain text it stands for an object the text no longer has. Every preset rejects it.

## Replacement characters

`replacement-characters` matches U+FFFD REPLACEMENT CHARACTER, which means an earlier decoding step failed on some bytes and substituted it, so the original character is lost. `prose` and `label` reject it; `source` omits it and leaves U+FFFD to the review, and the rule remains available for any custom policy. It is separate from `object-replacements` because the cause and remedy differ: recover the original text from its source with the right encoding rather than removing a dropped object placeholder. Across FLORES-200, U+FFFD appeared in 1 of 409,836 lines (mojibake); across the repository corpus, it appeared in 289 files and 2,936 places across 21 repositories, mostly deliberate uses in source code and tests (unicode-org unicodetools 92, PHP 28, Node 25, CLDR 16, TypeScript 15, and others) testing replacement behaviour and Unicode tooling. [Active matchers](../spec/core-1.md#active-matchers)

## Blank characters that are not spaces

`blank-substitutes` matches the characters that the Unicode Standard says display as empty space but that are neither whitespace nor default ignorable, so trimming leaves them and a name made of them looks empty. Each passes in the writing that uses it:

- U+2800 BRAILLE PATTERN BLANK is the space between words of Braille text: a run of it that a non-blank Braille pattern (U+2801–U+28FF) touches on either side passes.
- U+1D159 MUSICAL SYMBOL NULL NOTEHEAD "has no distinct visual appearance of its own"; it passes before a combining mark, such as a stem, which it carries.
- U+13441 EGYPTIAN HIEROGLYPH FULL BLANK and U+13442 HALF BLANK "are rendered as whitespace"; a run of them that an Egyptian hieroglyph touches on either side passes.

The Hangul fillers U+115F, U+1160, U+3164 and U+FFA0 display blank too, but Unicode makes them default ignorable, so `invisibles` refuses them with the other characters that display as nothing. `label` and `source` reject the rule; `prose` leaves it out. `blank` matches a text made only of characters that display blank: whitespace, default ignorable code points and the characters above. [Braille and musical symbols, The Unicode Standard 18.0, sections 21.1 and 21.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-21/) · [Egyptian blanks, section 11.4.3](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-11/) · [Derived properties](../../bounded-unicode/tools/ucd-18.0.0/DerivedCoreProperties.txt)

## Private-use and unassigned scalars

`private-use` matches private-use scalars (`Co`). `unassigned` matches category `Cn`, including reserved noncharacters. Inspection names the two categories and identifies noncharacters separately. [Unicode character data](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) · [Noncharacter property](../../bounded-unicode/tools/ucd-18.0.0/PropList.txt)

## Normalization and lines

NFC gives canonically equivalent spellings the same representation. A `non-nfc` finding covers the original segment whose NFC differs. Segments split before a scalar with combining class zero and `NFC_Quick_Check=Yes`. The repair performs canonical decomposition, ordering and composition, including Hangul, so it does not only compose: it decomposes the Devanagari nukta letters U+0958–U+095F and Hebrew presentation forms, which Unicode excludes from composition, and puts combining marks such as Arabic shadda and fatha in canonical order. A repaired text can be longer than its source; see [Length limits](#length-limits). Reordering or composing marks can change which character precedes a joiner. The guard and the final check preserve the `invisibles` requirement on both spellings. [Unicode normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

`cr` reports a CR followed by an LF (CRLF) or a lone CR as one span. The repair replaces each with a single LF. `line-breaks` matches CRLF once and also matches LF, vertical tab, form feed, CR, NEXT LINE (U+0085), line separator and paragraph separator. Decide how to join lines in the caller. [Unicode line-break data](../../bounded-unicode/tools/ucd-18.0.0/LineBreak.txt)
