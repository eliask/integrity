# Invisible characters that writing systems need

text-policy keeps an invisible character where a writing system documents its job in that exact place, such as a zero-width non-joiner (ZWNJ) between Persian letters, a zero-width joiner (ZWJ) after an Indic virama (the mark that removes a consonant's inherent vowel) or a zero-width space between Thai words, and refuses it everywhere else, because there it changes nothing a reader sees and can hide text or split a word so that a filter misses it. `prose@1` and `label@1` remove some unexplained ones as copy-paste debris, such as a zero-width space inside a Latin word or a non-joiner before a space, including one after an Indic virama at the end of a word. A spelling given up on purpose, such as a joiner that asks for a Latin ligature, or found in real text with its purpose unresolved, such as the Kannada virama, ZWJ, ZWNJ, is refused with a reason.

If a policy refuses text you consider legitimate, find its writing system below. Each case says what each preset does, which implemented context keeps the spelling, the source that documents it and how often it occurs. A documented spelling that is still refused is listed with what is missing: its context is not implemented yet, or no decision covers it yet. The cases, with their expected outcomes and sources in one machine-readable file, are in [audit-cases.txt](../tests/fixtures/invisibles/audit-cases.txt). [Invisibles and format characters](policies.md#invisibles-and-format-characters); [What each preset leaves alone](policies.md#what-each-preset-leaves-alone)

## How to read the cases

Each writing system lists its cases. A case gives its text, with every character other than ASCII written as `\u{XXXX}`, what it is, and what each preset and the review, which plain `text-inspect` runs, do with it as a file's bytes. Each legitimate spelling is followed by a nearby case that does not qualify. A case that is not a near miss also gives the reason: the evidence, the implemented context that keeps the spelling, its source and how often FLORES-200 contains it.

- **Documented spelling**: The cited standard or orthographic source supports it
- **Established practice**: Independent sources show real use, and its function is verified
- **Observed usage**: Found in real text; its purpose is unresolved
- **Deliberate restriction**: Legitimate, but outside what the presets are for, so every preset refuses it
- **Not a documented use**: A misuse, or a near miss of a legitimate case

Repetition in one corpus is not established practice: each FLORES-200 language variety is one translation team's work, so a sequence found in many of its sentences can be one translator's input-method habit. A spelling becomes established practice only when independent sources use it in the same words, its function is shown, and, where it is contested, a reader of the language confirms it; [the evidence for each observed spelling](#evidence-for-the-observed-spellings) says what is still missing.

The terms: ZWJ is U+200D ZERO WIDTH JOINER, ZWNJ U+200C ZERO WIDTH NON-JOINER, ZWSP U+200B ZERO WIDTH SPACE, WJ U+2060 WORD JOINER, CGJ U+034F COMBINING GRAPHEME JOINER and MVS U+180E MONGOLIAN VOWEL SEPARATOR. A virama is the mark that removes a consonant's inherent vowel in Indic scripts. TUS is The Unicode Standard, version 18.0, linked by chapter; a Unicode Technical Note (UTN) is not normative. Where a source cites a whole sequence, the letters around the invisible character can be ours.

FLORES-200 has 409,836 sentences in 204 language varieties, its dev and devtest splits. In the FLORES-200 entry, a context count is the number of sentences in varieties of that writing system in which the implemented context applies, and "this sequence" counts the sentences, of all 409,836, that contain the case's invisible characters together with the characters next to them in the case. [FLORES-200](https://github.com/facebookresearch/flores/blob/a6c830c6e1051fb4ac1a44b32358f00463f332bd/flores200/README.md); [Counting script](../tools/corpus/invisibles_incidence.py)

Cases that read differently from their neighbours:

- **Older representations pass.** The Bengali khanda ta written with a ZWJ (X17) and the Malayalam chillu and nta written with one (I26, I27) predate the characters that now encode them, and TUS says text still contains them; every preset passes them.
- **Some cases that are not documented uses pass every preset.** A ZWNJ after a Tamil pulli outside k.ssa and shrii (X18) passes, because the context after a virama is not limited to the documented consonants; a run of tatweels (X19) passes, because tatweel is a letter, not an invisible character.
- **A ZWJ between two joining Arabic letters passes, though two of its IDs end in n.** Between an Arabic letter that joins on both sides and one that joins on its right, a single ZWJ acts as ZWJ ZWNJ ZWJ, for backward compatibility: both letters stay joined and no ligature forms (P5n, P8n, X14). Every preset passes it, as it passes the longer spelling; the IDs are historical.
- **A byte-order mark inside text is refused, though older text used it as a no-break space.** Until Unicode 3.2, U+FEFF inside text was the only way to keep a line from breaking at a place without a space (X3, X3b); The Unicode Standard now asks for U+2060 WORD JOINER in new text and keeps U+FEFF for the byte-order mark. A byte-order mark left where one file was joined onto another (X3l) looks exactly the same, and no rule can tell the two apart, so every preset refuses it instead of deleting it: use U+2060 where the line must not break, and remove an accidental one. Only a byte-order mark that starts the text is removed, as a signature a paste brought along, never a second one (X3d).
- **A non-joiner after a virama at the end of a word is removed, though real text has it in many words.** Kannada, Malayalam, Oriya, Telugu, Bengali and Nepali text often ends a word with a virama and a ZWNJ (X9, I38 to I41). No standard gives it a job there: a word-final consonant already shows its virama (TUS 12.1, "Dead Consonants"), and the NLCI WinScript keyboards for nine Indic scripts and the Malar keyboards delete a ZWNJ typed before a space or punctuation. Shaped with and without it, every such word in FLORES-200 and in the repository corpus gives the same glyphs, advances and clusters in at least two fonts, and the same line-break opportunities. So `prose@1` and `label@1` remove it as debris, `source@1`, which changes nothing, refuses it, and the review notes it without a warning. Inside a word, before a consonant, the same ZWNJ is the documented explicit virama and passes. [What the written sources say](evidence/indic/written-sources.md#word-final-virama--zwnj-kannada-malayalam-odia-telugu-bengali-devanagari)
- **Only one of two zero-width spaces between words is kept.** `prose@1` and `label@1` remove the second of a doubled ZWSP between Southeast Asian words and keep the break (S11, X2); `source@1`, which changes nothing, refuses the second.

## Evidence for the observed spellings

Every preset refuses these spellings and none deletes them: each refusal names the spelling, and suggested cleaning leaves it for a person to judge. No standard, orthographic source or keyboard specification found says what the joiner does in any of them, except the Marathi A ZWJ CANDRA E, which a Government of India contribution to Unicode documents and which every preset now passes (I32). The counts are FLORES-200 dev and devtest sentences and distinct word spellings, and the same spellings in other independently made collections: localization projects, CLDR, and Wikipedia article text, HarfBuzz's 2015 test copy, which predates FLORES-200. A source counts once per lineage, so CLDR and its JSON form are one, and LibreOffice, GNOME and Firefox Kannada, which credit the same translator, count as three lineages though they may be one. [Every match with its file and commit](evidence/indic/independent-sources.md) · [What the written sources say](evidence/indic/written-sources.md)

- **ZWJ and ZWNJ together after a virama, Kannada (I33)**
  - **FLORES-200.** 100 in 90
  - **Same word elsewhere.** Wikipedia 2
  - **Written source.** None; L2/04-279 defines no other ZWNJ function
- **ZWNJ after a Malayalam chillu, before a letter (I34) or at the end of a word (I42)**
  - **FLORES-200.** 69 in 58, and 17 in 9
  - **Same word elsewhere.** Wikipedia 11 and 5
  - **Written source.** None
- **ZWSP between a virama and a consonant, Telugu (I35)**
  - **FLORES-200.** 42 in 33
  - **Same word elsewhere.** None
  - **Written source.** None; TUS 12.7 keeps a Telugu virama visible with ZWNJ
- **ZWNJ after an Ol Chiki letter, at the end of a word (I37, I44) or inside it (I36)**
  - **FLORES-200.** 38 in 38, and 8 in 9
  - **Same word elsewhere.** Firefox 2, and none
  - **Written source.** None
- **ZWNJ after a Sinhala vowel sign, once or repeated (I43)**
  - **FLORES-200.** 3 sentences
  - **Same word elsewhere.** None
  - **Written source.** None; the Sri Lankan standard SLS 1134 uses ZWNJ only for stand-alone vowel signs, yansaya and repaya

What would settle each: independent use in the same words, and a function in shaping, segmentation or reading that a source documents or a reader of the language can explain.

<!-- BEGIN GENERATED: invisibles-by-writing-system -->
## Western and CJK

### Western

- **W1** `base\u{2060}+delta`: WJ: no break in base+delta
  - **Presets.** `prose@1`: Passes. `label@1`: Removes U+2060 (`word-joiners@1`). `source@1`: Refuses (`word-joiners@1`). Review: Notes: word joiner.
  - **Evidence.** Documented spelling. **Implemented context.** `word-joiners@1`: a WJ between two visible characters, or both WJs bracketing a thin space. **Source.** [TUS 23.2.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Line and Word Breaking, Word Joiner. **FLORES-200.** `word-joiners@1`: 0 of 255,143 Latin-script sentences; this sequence: none.
- **W1n** `base\u{2060}\u{2060}+delta`: a run of word joiners, near miss of W1
  - **Presets.** `prose@1`: Removes 2 U+2060 (`paste-debris@1`). `label@1`: Removes 2 U+2060 (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **W2** `a\u{205E}\u{2060}plomb`: WJ after VERTICAL FOUR DOTS in dictionary a.plomb
  - **Presets.** `prose@1`: Passes. `label@1`: Removes U+2060 (`word-joiners@1`). `source@1`: Refuses (`word-joiners@1`). Review: Notes: word joiner.
  - **Evidence.** Documented spelling. **Implemented context.** `word-joiners@1`: a WJ between two visible characters, or both WJs bracketing a thin space. **Source.** [TUS 6.2.8](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-6/) Hyphenation Point and Dictionary Syllabification. **FLORES-200.** `word-joiners@1`: 0 of 255,143 Latin-script sentences; this sequence: none.
- **W2n** `a\u{2060} plomb`: a word joiner beside a space, near miss of W2
  - **Presets.** `prose@1`: Removes U+2060 (`paste-debris@1`). `label@1`: Removes U+2060 (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **W3** `Wach\u{00AD}stube`: Soft hyphen German Wach-stube
  - **Presets.** `prose@1`: Passes. `label@1`: Removes U+00AD (`soft-hyphens@1`). `source@1`: Refuses (`soft-hyphens@1`). Review: Notes: soft hyphen.
  - **Evidence.** Documented spelling. **Implemented context.** `soft-hyphens@1`: every soft hyphen. **Source.** [TUS 23.2.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Line and Word Breaking, Hyphenation. **FLORES-200.** `soft-hyphens@1`: 11 of 255,143 Latin-script sentences; this sequence: none.
- **W3n** `Wach\u{00AD}\u{00AD}stube`: two soft hyphens in a row, near miss of W3
  - **Presets.** `prose@1`: Removes U+00AD (`paste-debris@1`). `label@1`: Removes 2 U+00AD (`soft-hyphens@1`). `source@1`: Refuses (`soft-hyphens@1`). Review: Notes: soft hyphen.
- **W4** `f\u{200D}ine`: ZWJ requests f+i ligature
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Deliberate restriction. **Implemented context.** None. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures, Implementation Notes. **FLORES-200.** this sequence: none.
- **W5** `Auf\u{200C}lage`: ZWNJ blocks f+l ligature at compound seam (Auf-lage)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Deliberate restriction. **Implemented context.** None. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures, Non-joiner. **FLORES-200.** this sequence: none.
- **W6** `t\u{0361}\u{034F}\u{0301}s`: CGJ keeps acute above a ligature tie (t-s)
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `reordering-cgj`: a CGJ between two combining marks whose combining classes descend. **Source.** [TUS 7.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-7/) Combining Marks, Figure 7-11. **FLORES-200.** `reordering-cgj`: 0 of 255,143 Latin-script sentences; this sequence: none.
- **W6n** `t\u{0301}\u{034F}\u{0361}s`: CGJ between marks already in canonical order, near miss of W6
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
- **W7** `c\u{034F}h`: CGJ blocks the Slovak ch contraction in collation
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
  - **Evidence.** Deliberate restriction. **Implemented context.** None. **Source.** [TUS 23.2.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Combining Grapheme Joiner, CGJ and Collation. **FLORES-200.** this sequence: none.
- **W8** `Bonjour\u{202F}!`: NNBSP before ! in French
  - **Presets.** `prose@1`: Passes. `label@1`: Repairs to `Bonjour !` (`space-variants@1`). `source@1`: Passes. Review: Notes: space variant.
  - **Evidence.** Documented spelling. **Implemented context.** `space-variants@1`: every no-break or width space. **Source.** [TUS 6.2.3](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-6/) Space Characters, Narrow No-Break Space. **FLORES-200.** `space-variants@1`: 1,705 of 255,143 Latin-script sentences; this sequence: none.
- **W8n** `Bonjour\u{202F}\u{202F}!`: two narrow no-break spaces, near miss of W8
  - **Presets.** `prose@1`: Passes. `label@1`: Refuses (`repeated-spaces@1`). `source@1`: Passes. Review: Notes: space variant.
- **W9** `a\u{2060}\u{2009}\u{2060}b`: WJ bracketing a thin space, no break on either side
  - **Presets.** `prose@1`: Passes. `label@1`: Repairs to `a b` (`space-variants@1`, `word-joiners@1`). `source@1`: Refuses (`word-joiners@1`). Review: Notes: space variant, word joiner.
  - **Evidence.** Documented spelling. **Implemented context.** `space-variants@1`: every no-break or width space; `word-joiners@1`: a WJ between two visible characters, or both WJs bracketing a thin space. **Source.** [TUS 23.2.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Line and Word Breaking, Word Joiner. **FLORES-200.** `space-variants@1`: 1,705 of 255,143 Latin-script sentences; `word-joiners@1`: 0 of 255,143 Latin-script sentences; this sequence: none.
- **W9n** `a\u{2060}\u{2009}b`: a thin space with a word joiner on one side only, near miss of W9
  - **Presets.** `prose@1`: Removes U+2060 (`paste-debris@1`). `label@1`: Repairs to `a b` (`paste-debris@1`, `space-variants@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner; notes: space variant.
- **W9r** `a\u{2060}\u{2060}\u{2009}\u{2060}\u{2060}b`: a thin space between two runs of word joiners, near miss of W9
  - **Presets.** `prose@1`: Removes 4 U+2060 (`paste-debris@1`). `label@1`: Repairs to `a b` (`paste-debris@1`, `space-variants@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner; notes: space variant.
- **W10** `a\u{2060}\u{2015}\u{2060}b`: WJ bracketing a horizontal bar
  - **Presets.** `prose@1`: Passes. `label@1`: Removes 2 U+2060 (`word-joiners@1`). `source@1`: Refuses (`word-joiners@1`). Review: Notes: word joiner.
  - **Evidence.** Documented spelling. **Implemented context.** `word-joiners@1`: a WJ between two visible characters, or both WJs bracketing a thin space. **Source.** [TUS 23.2.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Line and Word Breaking, Word Joiner. **FLORES-200.** `word-joiners@1`: 0 of 255,143 Latin-script sentences; this sequence: none.
- **W10n** `a \u{2060}\u{2015}\u{2060} b`: a bracketed horizontal bar between spaces, near miss of W10
  - **Presets.** `prose@1`: Removes 2 U+2060 (`paste-debris@1`). `label@1`: Removes 2 U+2060 (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **X1** `java\u{200B}script`: ZWSP inside the Latin word java-script
  - **Presets.** `prose@1`: Removes U+200B (`paste-debris@1`). `label@1`: Removes U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: hidden spacing.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 23.2.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Line and Word Breaking, Zero Width Space (for languages without visible word spacing). **FLORES-200.** this sequence: none.
- **X3** `a\u{FEFF}b`: BOM inside text: the zero-width no-break space of older text, refused because a signature left by joining files looks the same
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: byte-order mark inside text.
  - **Evidence.** Deliberate restriction. **Implemented context.** None. **Source.** [TUS 23.8.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Byte Order Mark (use U+2060 instead). **FLORES-200.** this sequence: none.
- **X3b** `a\u{FEFF}\u{2015}\u{FEFF}b`: BOM on both sides of a horizontal bar, as older text kept it from breaking
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: byte-order mark inside text.
  - **Evidence.** Deliberate restriction. **Implemented context.** None. **Source.** [TUS 23.2.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Line and Word Breaking (U+FEFF before Unicode 3.2) and 23.8.1 Byte Order Mark. **FLORES-200.** this sequence: none.
- **X3d** `\u{FEFF}\u{FEFF}a`: two BOMs at the start: the second is no signature
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: byte-order mark inside text; notes: file signature.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 23.8.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Byte Order Mark (a signature starts a file). **FLORES-200.** this sequence: none.
- **X3l** `a\u{000A}\u{FEFF}b`: a BOM at the start of a later line, where a joined file began
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`, `line-breaks@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: byte-order mark inside text.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 23.8.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Byte Order Mark (a signature starts a file). **FLORES-200.** this sequence: none.
- **X16** `\u{034F}`: CGJ as blank name
  - **Presets.** `prose@1`: Refuses (`detached-marks@1`, `invisibles@1`). `label@1`: Refuses (`blank@1`, `detached-marks@1`, `invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** No primary source found. **FLORES-200.** this sequence: none.

### CJK

- **C1** `\u{65E5}\u{672C}\u{8A9E}\u{200B}\u{306E}\u{6587}\u{7AE0}`: ZWSP word break in Japanese
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `word-break-zwsp`: the first ZWSP between two Southeast Asian letters, or between two Japanese letters one of them kana. **Source.** [TUS 23.2.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Line and Word Breaking, Zero Width Space. **FLORES-200.** `word-break-zwsp`: 0 of 10,045 Chinese, Japanese and Korean sentences; this sequence: none.
- **C1n** `\u{65E5}\u{672C}\u{200B}\u{8A9E}`: ZWSP between two ideographs, near miss of C1
  - **Presets.** `prose@1`: Removes U+200B (`paste-debris@1`). `label@1`: Removes U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: hidden spacing.
- **C1b** `\u{3053}\u{308C}\u{200B}\u{306F}\u{3000}`: ZWSP between kana words
  - **Presets.** `prose@1`: Removes U+3000 (`line-end-whitespace@1`). `label@1`: Removes U+3000 (`outer-whitespace@1`). `source@1`: Passes. Review: Notes: outer whitespace.
  - **Evidence.** Documented spelling. **Implemented context.** `word-break-zwsp`: the first ZWSP between two Southeast Asian letters, or between two Japanese letters one of them kana. **Source.** [TUS 23.2.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Line and Word Breaking, Zero Width Space. **FLORES-200.** `word-break-zwsp`: 0 of 10,045 Chinese, Japanese and Korean sentences; this sequence: none.
- **C1bn** `\u{3053}\u{308C}\u{200B}a`: ZWSP between kana and a Latin letter, near miss of C1b
  - **Presets.** `prose@1`: Removes U+200B (`paste-debris@1`). `label@1`: Removes U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: hidden spacing.
- **C2** `\u{3131}\u{200B}\u{314F}`: ZWSP separates Hangul compatibility jamo
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `jamo-separator`: a ZWSP or WJ between two Hangul compatibility jamo. **Source.** [TUS 18.6.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-18/) Hangul Compatibility Jamo, Table 18-11. **FLORES-200.** `jamo-separator`: 0 of 10,045 Chinese, Japanese and Korean sentences; this sequence: none.
- **C2n** `\u{AC00}\u{200B}\u{AC01}`: ZWSP between Hangul syllables, near miss of C2
  - **Presets.** `prose@1`: Removes U+200B (`paste-debris@1`). `label@1`: Removes U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: hidden spacing.
- **C3** `\u{3131}\u{2060}\u{314F}`: WJ separates Hangul compatibility jamo, no break
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `jamo-separator`: a ZWSP or WJ between two Hangul compatibility jamo. **Source.** [TUS 18.6.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-18/) Hangul Compatibility Jamo, Table 18-11. **FLORES-200.** `jamo-separator`: 0 of 10,045 Chinese, Japanese and Korean sentences; this sequence: none.
- **C3r** `\u{3131}\u{2060}\u{2060}\u{314F}`: two WJ between compatibility jamo, near miss of C3
  - **Presets.** `prose@1`: Removes 2 U+2060 (`paste-debris@1`). `label@1`: Removes 2 U+2060 (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **C3n** `\u{AC00}\u{2060}\u{AC01}`: WJ between Hangul syllables: an ordinary word joiner
  - **Presets.** `prose@1`: Passes. `label@1`: Removes U+2060 (`word-joiners@1`). `source@1`: Refuses (`word-joiners@1`). Review: Notes: word joiner.
  - **Evidence.** Documented spelling. **Implemented context.** `word-joiners@1`: a WJ between two visible characters, or both WJs bracketing a thin space. **Source.** [TUS 23.2.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Line and Word Breaking, Word Joiner. **FLORES-200.** `word-joiners@1`: 0 of 10,045 Chinese, Japanese and Korean sentences; this sequence: none.
- **C4** `\u{845B}\u{E0100}`: IVS on a Japanese ideograph
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `registered-variation`: a variation selector directly after its registered base. **Source.** [IVD_Sequences.txt](../../bounded-unicode/tools/ucd-18.0.0/IVD_Sequences.txt) 845B E0100. **FLORES-200.** `registered-variation`: 0 of 10,045 Chinese, Japanese and Korean sentences; this sequence: none.
- **C4n** `a\u{E0100}`: ideographic selector after a Latin letter, near miss of C4
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unexplained variation selectors.

## Persian, Arabic and Hebrew

### Persian

- **P1** `\u{06A9}\u{062A}\u{0627}\u{0628}\u{200C}\u{0647}\u{0627}`: ZWNJ Persian plural ketab-ha
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `joining-zwnj`: a ZWNJ between two letters of one cursive script, or after an Arabic-script digit before a letter. **Source.** [TUS 9.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Arabic, The Non-joiner and the Joiner. **FLORES-200.** `joining-zwnj`: 1,589 of 44,198 Arabic-script sentences; this sequence: 27 (pes_Arab 26, prs_Arab 1).
- **P1n** `\u{06A9}\u{062A}\u{0627}\u{0628}\u{200C} \u{0647}\u{0627}`: ZWNJ before a space, near miss of P1
  - **Presets.** `prose@1`: Removes U+200C (`paste-debris@1`). `label@1`: Removes U+200C (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Notes: non-joiner at a word boundary.
- **P2** `\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}`: ZWNJ verbal prefix mi-khaham
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `joining-zwnj`: a ZWNJ between two letters of one cursive script, or after an Arabic-script digit before a letter. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures (nondefault joining in Persian). **FLORES-200.** `joining-zwnj`: 1,589 of 44,198 Arabic-script sentences; this sequence: 26 (pes_Arab 25, prs_Arab 1).
- **X5** `\u{0645}\u{06CC}\u{200C}\u{064E}\u{062E}\u{0648}`: Tashkil after ZWNJ
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 9.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Arabic, Tashkil Nonspacing Marks. **FLORES-200.** this sequence: none.
- **X14** `\u{0628}\u{200D}\u{0633}\u{062A}`: ZWJ between already-joining Persian letters inside a word: no ligature, as ZWJ ZWNJ ZWJ, for backward compatibility
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `arabic-ligature-control`: a ZWJ between an Arabic letter that joins on both sides and one that joins on its right, or ZWJ ZWNJ (ZWJ) between two Arabic letters. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures. **FLORES-200.** `arabic-ligature-control`: 0 of 44,198 Arabic-script sentences; this sequence: none.

### Arabic

- **P3** `\u{0635}\u{200C}\u{0644}`: ZWNJ breaks sad+lam joining
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `joining-zwnj`: a ZWNJ between two letters of one cursive script, or after an Arabic-script digit before a letter. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures, Figure 23-1. **FLORES-200.** `joining-zwnj`: 1,589 of 44,198 Arabic-script sentences; this sequence: none.
- **P3n** `\u{0635}\u{200C}a`: ZWNJ between an Arabic and a Latin letter, near miss of P3
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **P4** `\u{0661}\u{0664}\u{0661}\u{0665} \u{0647}\u{200D}`: ZWJ hijri marker heh after year
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `joining-form-zwj`: a ZWJ after a dual-joining letter at a word end, or before a right-joining Arabic letter at a word start. **Source.** [TUS 9.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Arabic, The Non-joiner and the Joiner, Figure 9-2. **FLORES-200.** `joining-form-zwj`: 1 of 44,198 Arabic-script sentences; this sequence: none.
- **P4n** `\u{0627}\u{200D}`: ZWJ after a right-joining letter at a word end, near miss of P4
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **P5** `\u{0647}\u{200D}.`: ZWJ hijri marker heh before full stop
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `joining-form-zwj`: a ZWJ after a dual-joining letter at a word end, or before a right-joining Arabic letter at a word start. **Source.** [TUS 9.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Arabic, The Non-joiner and the Joiner, Figure 9-2. **FLORES-200.** `joining-form-zwj`: 1 of 44,198 Arabic-script sentences; this sequence: none.
- **P5n** `\u{0647}\u{200D}\u{0645}`: ZWJ between two joining letters: both joined, no ligature, as ZWJ ZWNJ ZWJ, for backward compatibility
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `arabic-ligature-control`: a ZWJ between an Arabic letter that joins on both sides and one that joins on its right, or ZWJ ZWNJ (ZWJ) between two Arabic letters. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures. **FLORES-200.** `arabic-ligature-control`: 0 of 44,198 Arabic-script sentences; this sequence: none.
- **P19n** `\u{062F}\u{200D}\u{0645}`: ZWJ after a letter that joins on its right only, before a joining letter, near miss of P5n, P8n and X14
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **P20n** `\u{0647}\u{200D}\u{0621}`: ZWJ between a joining letter and a non-joining letter, near miss of P5n, P8n and X14
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **P6** `\u{200D}\u{063A}\u{200D}`: ZWJ ghain ZWJ: medial form in isolation
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `joining-form-zwj`: a ZWJ after a dual-joining letter at a word end, or before a right-joining Arabic letter at a word start. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures, Figure 23-2. **FLORES-200.** `joining-form-zwj`: 1 of 44,198 Arabic-script sentences; this sequence: none.
- **P6n** `\u{200D}\u{0621}`: ZWJ before a non-joining letter, near miss of P6
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **P7** `\u{200D}\u{0647}`: ZWJ before heh: final form in isolation
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `joining-form-zwj`: a ZWJ after a dual-joining letter at a word end, or before a right-joining Arabic letter at a word start. **Source.** [TUS 9.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Arabic, The Non-joiner and the Joiner. **FLORES-200.** `joining-form-zwj`: 1 of 44,198 Arabic-script sentences; this sequence: none.
- **P7n** `\u{200D}a`: ZWJ before a Latin letter: a cursive connection only handwriting-like Latin fonts show
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Deliberate restriction. **Implemented context.** None. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures. **FLORES-200.** this sequence: none.
- **P8** `\u{0644}\u{200D}\u{0627}`: ZWJ between lam and alef: connected, no ligature
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `arabic-ligature-control`: a ZWJ between an Arabic letter that joins on both sides and one that joins on its right, or ZWJ ZWNJ (ZWJ) between two Arabic letters. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures. **FLORES-200.** `arabic-ligature-control`: 0 of 44,198 Arabic-script sentences; this sequence: none.
- **P8n** `\u{0644}\u{200D}\u{0645}`: ZWJ between lam and meem: both joined, no ligature, as ZWJ ZWNJ ZWJ, for backward compatibility
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `arabic-ligature-control`: a ZWJ between an Arabic letter that joins on both sides and one that joins on its right, or ZWJ ZWNJ (ZWJ) between two Arabic letters. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures. **FLORES-200.** `arabic-ligature-control`: 0 of 44,198 Arabic-script sentences; this sequence: none.
- **P9** `\u{0644}\u{200D}\u{200C}\u{0645}`: X ZWJ ZWNJ Y: X cursive, Y isolated
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `arabic-ligature-control`: a ZWJ between an Arabic letter that joins on both sides and one that joins on its right, or ZWJ ZWNJ (ZWJ) between two Arabic letters. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures, Non-joiner. **FLORES-200.** `arabic-ligature-control`: 0 of 44,198 Arabic-script sentences; this sequence: none.
- **P9n** `a\u{200D}\u{200C}b`: ZWJ ZWNJ between Latin letters: cursive joining control only handwriting-like Latin fonts show
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Deliberate restriction. **Implemented context.** None. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures, Non-joiner. **FLORES-200.** this sequence: none.
- **P10** `\u{0644}\u{200D}\u{200C}\u{200D}\u{0627}`: X ZWJ ZWNJ ZWJ Y: no ligature, both cursive
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `arabic-ligature-control`: a ZWJ between an Arabic letter that joins on both sides and one that joins on its right, or ZWJ ZWNJ (ZWJ) between two Arabic letters. **Source.** [TUS 23.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Cursive Connection and Ligatures, Non-joiner. **FLORES-200.** `arabic-ligature-control`: 0 of 44,198 Arabic-script sentences; this sequence: none.
- **P10n** `\u{0644}\u{200D}\u{200C}\u{200D}\u{0621}`: ZWJ ZWNJ ZWJ before a non-joining letter, near miss of P10
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **P11** `\u{0628}\u{0640}\u{0633}\u{0640}\u{0645}`: Tatweel stretching
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** None needed: no invisible character. **Source.** [TUS 9.2.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Arabic Ligatures, Optional Features. **FLORES-200.** this sequence: none.
- **X19** `\u{0628}\u{0640}\u{0640}\u{0640}\u{0640}\u{0640}\u{0640}\u{0640}\u{0640}\u{0633}`: A run of eight tatweels
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Not a documented use. **Implemented context.** None needed: no invisible character. **Source.** No source limits tatweel runs. **FLORES-200.** this sequence: none.
- **P18** `\u{061C}4 - 1 = 3`: ALM before digits of an Arabic formula
  - **Presets.** `prose@1`: Passes. `label@1`: Refuses (`direction-marks@1`). `source@1`: Refuses (`direction-marks@1`). Review: Notes: direction mark.
  - **Evidence.** Documented spelling. **Implemented context.** `direction-marks@1`: every direction mark. **Source.** [UAX #9](https://www.unicode.org/reports/tr9/tr9-52.html) implicit directional marks; [TUS 23.2.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Bidirectional Ordering Controls. **FLORES-200.** `direction-marks@1`: 52 of 44,198 Arabic-script sentences; this sequence: none.
- **P18n** `\u{061C}\u{061C}4 - 1`: two ALM in a row, near miss of P18
  - **Presets.** `prose@1`: Removes U+061C (`paste-debris@1`). `label@1`: Refuses (`direction-marks@1`). `source@1`: Refuses (`direction-marks@1`). Review: Notes: direction mark.
- **X5j** `\u{0628}\u{200D}\u{064E}\u{0633}`: Tashkil after ZWJ
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 9.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Arabic, Tashkil Nonspacing Marks. **FLORES-200.** this sequence: none.

### Hebrew

- **P12** `\u{05D0}\u{05B2}\u{200C}\u{05BD}`: ZWNJ: left-positioned meteg with hataf patah
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `meteg-joiner`: a ZWJ or ZWNJ between a Hebrew point and a meteg. **Source.** [TUS 9.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Hebrew, Meteg. **FLORES-200.** `meteg-joiner`: 0 of 4,018 Hebrew sentences; this sequence: none.
- **P12n** `\u{05D0}\u{200C}\u{05BD}`: ZWNJ between a letter and meteg, near miss of P12
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **P12b** `\u{05D0}\u{05B2}\u{200C}\u{05BD}\u{05DE}`: ZWNJ left meteg with hataf patah, letter follows
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `meteg-joiner`: a ZWJ or ZWNJ between a Hebrew point and a meteg. **Source.** [TUS 9.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Hebrew, Meteg. **FLORES-200.** `meteg-joiner`: 0 of 4,018 Hebrew sentences; this sequence: none.
- **P12bn** `\u{05D0}\u{05B2}\u{200C}\u{05B8}\u{05DE}`: ZWNJ before a point other than meteg, near miss of P12b
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **P13** `\u{05D0}\u{05B2}\u{200D}\u{05BD}`: ZWJ: medial meteg with hataf patah
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `meteg-joiner`: a ZWJ or ZWNJ between a Hebrew point and a meteg. **Source.** [TUS 9.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Hebrew, Meteg. **FLORES-200.** `meteg-joiner`: 0 of 4,018 Hebrew sentences; this sequence: none.
- **P13n** `\u{05D0}\u{05B2}\u{200D}\u{05B8}`: ZWJ before a point other than meteg, near miss of P13
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **P14** `\u{05D0}\u{05BD}\u{034F}\u{05B2}`: CGJ: right-positioned meteg before hataf patah
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `reordering-cgj`: a CGJ between two combining marks whose combining classes descend. **Source.** [TUS 9.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Hebrew, Meteg. **FLORES-200.** `reordering-cgj`: 0 of 4,018 Hebrew sentences; this sequence: none.
- **P14n** `\u{05D0}\u{05B2}\u{034F}\u{05BD}`: CGJ between points already in canonical order, near miss of P14
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
- **P15** `\u{05D1}\u{05BD}\u{034F}\u{05B0}`: CGJ: meteg right of sheva
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `reordering-cgj`: a CGJ between two combining marks whose combining classes descend. **Source.** [TUS 9.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Hebrew, Meteg. **FLORES-200.** `reordering-cgj`: 0 of 4,018 Hebrew sentences; this sequence: none.
- **P15n** `\u{05D1}\u{034F}\u{05BD}`: CGJ directly after a letter, near miss of P15
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
- **P16** `\u{05DC}\u{05B7}\u{034F}\u{05B4}\u{05DD}`: CGJ: patah before hiriq (Yerushalaim ending)
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `reordering-cgj`: a CGJ between two combining marks whose combining classes descend. **Source.** [TUS 23.2.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Combining Grapheme Joiner, Blocking Reordering. **FLORES-200.** `reordering-cgj`: 0 of 4,018 Hebrew sentences; this sequence: none.
- **P16n** `\u{05DC}\u{05B4}\u{034F}\u{05B7}\u{05DD}`: CGJ between hiriq and patah, already in canonical order, near miss of P16
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
- **P17** `\u{05E9}\u{05DC}\u{05D5}\u{05DD}\u{200E} 5`: LRM after Hebrew word before digit
  - **Presets.** `prose@1`: Passes. `label@1`: Refuses (`direction-marks@1`). `source@1`: Refuses (`direction-marks@1`). Review: Notes: direction mark.
  - **Evidence.** Documented spelling. **Implemented context.** `direction-marks@1`: every direction mark. **Source.** [UAX #9](https://www.unicode.org/reports/tr9/tr9-52.html) implicit directional marks; [TUS 23.2.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Bidirectional Ordering Controls. **FLORES-200.** `direction-marks@1`: 0 of 4,018 Hebrew sentences; this sequence: none.
- **P17n** `\u{05E9}\u{05DC}\u{05D5}\u{05DD}\u{200E}\u{200E} 5`: two LRM in a row, near miss of P17
  - **Presets.** `prose@1`: Removes U+200E (`paste-debris@1`). `label@1`: Refuses (`direction-marks@1`). `source@1`: Refuses (`direction-marks@1`). Review: Notes: direction mark.

## Indic and Southeast Asian

### Devanagari

- **I1** `\u{0915}\u{094D}\u{200C}\u{0937}`: ZWNJ explicit virama k.ssa
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari, Explicit Virama, Figure 12-4. **FLORES-200.** `virama-joiner`: 207 of 20,090 Devanagari sentences; this sequence: none.
- **I1n** `\u{0915}\u{200C}\u{0937}`: ZWNJ between consonants without a virama, near miss of I1
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I2** `\u{0915}\u{094D}\u{200D}\u{0937}`: ZWJ half-form k.ssa
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari, Explicit Half-Consonants, Figure 12-5. **FLORES-200.** `virama-joiner`: 207 of 20,090 Devanagari sentences; this sequence: none.
- **I2n** `\u{0915}\u{200D}\u{0937}`: ZWJ between consonants without a virama, near miss of I2
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I3** `\u{0917}\u{094D}\u{200D}`: ZWJ independent half-form ga, word end
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari, Figure 12-6. **FLORES-200.** `virama-joiner`: 207 of 20,090 Devanagari sentences; this sequence: 206 (hne_Deva 93, npi_Deva 65, mar_Deva 44, ...).
- **I3n** `\u{0917}\u{200D}`: ZWJ after a consonant at a word end, no virama, near miss of I3
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I4** `\u{0926}\u{0930}\u{094D}\u{200D}\u{092F}\u{093E}`: RA VIRAMA ZWJ: eyelash ra, the Unicode 2.0 compatibility form (darya)
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Rendering Devanagari, rule R5a. **FLORES-200.** `virama-joiner`: 207 of 20,090 Devanagari sentences; this sequence: 109 (npi_Deva 57, mar_Deva 44, hne_Deva 8).
- **I4n** `\u{0926}\u{0930}\u{094D}\u{200D}\u{200D}\u{092F}\u{093E}`: two ZWJ after a virama, near miss of I4
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I5** `\u{0924}\u{094D}\u{200C}\u{0930}\u{093F}`: ZWNJ blocks i-matra reordering (R16)
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Rendering Devanagari, rule R16. **FLORES-200.** `virama-joiner`: 207 of 20,090 Devanagari sentences; this sequence: none.
- **X8** `\u{092E}\u{0939}\u{093E}\u{200C}\u{0930}\u{093E}\u{0937}\u{094D}\u{091F}\u{094D}\u{0930}`: ZWNJ after Devanagari matra
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari (documents ZWNJ only after a virama). **FLORES-200.** this sequence: none.
- **I6** `\u{0930}\u{200D}\u{094D}\u{092F}`: RA ZWJ VIRAMA YA: RA with reduced YA (Braj Bhasha)
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Rendering Devanagari, Alternative Forms of Cluster-Initial RA. **FLORES-200.** `virama-joiner`: 207 of 20,090 Devanagari sentences; this sequence: none.
- **I6n** `\u{0930}\u{200D}\u{0915}`: ZWJ between consonants, no virama follows, near miss of I6
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **X9** `\u{0915}\u{094D}\u{200C} `: ZWNJ after a virama at the end of a word, removed as debris (FLORES-200 Nepali and Sanskrit pattern)
  - **Presets.** `prose@1`: Removes U+0020 and U+200C (`line-end-whitespace@1`, `paste-debris@1`). `label@1`: Removes U+0020 and U+200C (`outer-whitespace@1`, `paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Notes: non-joiner at a word boundary, outer whitespace.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** NLCI WinScript and Malar keyboards delete it before a space or punctuation; [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari, Dead Consonants. **FLORES-200.** this sequence: 14 (npi_Deva 10, san_Deva 4).
- **I32** `\u{0905}\u{200D}\u{0945}\u{0932}`: Marathi A ZWJ candra E, the vowel of English apple (FLORES-200 pattern, also in CLDR, Organic Maps and Marathi Wikipedia)
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `indic-ligature-control`: a ZWJ or ZWNJ that requests or blocks a documented Bengali, Oriya or Marathi ligature. **Source.** L2/07-255 CDAC GIST remarks on ZWJ and ZWNJ, Marathi examples; [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari, Table 12-1 gives U+0972 for new text. **FLORES-200.** `indic-ligature-control`: 20 of 20,090 Devanagari sentences; this sequence: 20 (mar_Deva 20).
- **I32n** `\u{0905}\u{200D}\u{0947}\u{0932}`: ZWJ between A and a vowel sign other than candra E, near miss of I32
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.

### Bengali

- **I7** `\u{09B0}\u{200D}\u{09CD}\u{09AF}\u{09BE}\u{09AC}`: RA ZWJ VIRAMA YA: ya-phalaa after ra (rab)
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Bengali, Interaction of Repha and Ya-phalaa. **FLORES-200.** `virama-joiner`: 19 of 6,027 Bengali sentences; this sequence: 5 (ben_Beng 5).
- **I7n** `\u{09B0}\u{200D}\u{09AF}`: ZWJ between consonants, no virama follows, near miss of I7
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I8** `\u{0997}\u{200D}\u{09C1}\u{09A3}`: ZWJ requests ga+u ligature, inside word
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `indic-ligature-control`: a ZWJ or ZWNJ that requests or blocks a documented Bengali, Oriya or Marathi ligature. **Source.** [TUS 12.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Bengali, Figure 12-12. **FLORES-200.** `indic-ligature-control`: 0 of 6,027 Bengali sentences; this sequence: none.
- **I8n** `\u{0997}\u{200D}\u{09C7}`: ZWJ before a vowel sign the ligature list does not name, near miss of I8
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I9** `\u{0997}\u{200C}\u{09C1}\u{09A3}`: ZWNJ blocks ga+u ligature, inside word
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `indic-ligature-control`: a ZWJ or ZWNJ that requests or blocks a documented Bengali, Oriya or Marathi ligature. **Source.** [TUS 12.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Bengali, Figure 12-13. **FLORES-200.** `indic-ligature-control`: 0 of 6,027 Bengali sentences; this sequence: none.
- **I9n** `\u{0995}\u{200C}\u{09C1}`: ZWNJ after a consonant the ligature list does not name, near miss of I9
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I10** `\u{0985}\u{09A8}\u{09C1}\u{0997}\u{200C}\u{09C1}`: ZWNJ blocks ga+u ligature, word end
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `indic-ligature-control`: a ZWJ or ZWNJ that requests or blocks a documented Bengali, Oriya or Marathi ligature. **Source.** [TUS 12.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Bengali, Figure 12-13. **FLORES-200.** `indic-ligature-control`: 0 of 6,027 Bengali sentences; this sequence: none.
- **I10n** `\u{0985}\u{09A8}\u{09C1}\u{0997}\u{200C}`: ZWNJ at the end of a word, no sign follows, near miss of I10
  - **Presets.** `prose@1`: Removes U+200C (`paste-debris@1`). `label@1`: Removes U+200C (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I11** `\u{09A4}\u{09CD}\u{200C}\u{09A4}`: ZWNJ explicit hasant in tta
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Bengali, Khanda Ta, Figure 12-14. **FLORES-200.** `virama-joiner`: 19 of 6,027 Bengali sentences; this sequence: none.
- **I11n** `\u{09A4}\u{200C}\u{09A4}`: ZWNJ between consonants without a hasant, near miss of I11
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I12** `\u{1CF5}\u{200C}\u{0995}`: ZWNJ after jihvamuliya before ka (linear form)
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `indic-ligature-control`: a ZWJ or ZWNJ that requests or blocks a documented Bengali, Oriya or Marathi ligature. **Source.** [TUS 12.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Bengali, Jihvamuliya and Upadhmaniya. **FLORES-200.** `indic-ligature-control`: 0 of 6,027 Bengali sentences; this sequence: none.
- **I12n** `\u{1CF5}\u{200D}\u{0995}`: ZWJ after jihvamuliya, near miss of I12
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **X17** `\u{0989}\u{09A4}\u{09CD}\u{200D}\u{09B8}\u{09AC}`: Legacy khanda ta, the representation before Unicode 4.1
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Bengali, Khanda Ta (use U+09CE in new text). **FLORES-200.** `virama-joiner`: 19 of 6,027 Bengali sentences; this sequence: none.

### Gurmukhi

- **I13** `\u{0A38}\u{0A4D}\u{200D}\u{0A35} \u{0A38}\u{0A4D}\u{200C}\u{0A35}`: ZWJ / ZWNJ after virama s.va
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.3](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Gurmukhi, Table 12-20. **FLORES-200.** `virama-joiner`: 0 of 2,009 Gurmukhi sentences; this sequence: none.
- **I13n** `\u{0A38}\u{200D}\u{0A35}`: ZWJ between consonants without a virama, near miss of I13
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.

### Gujarati

- **I14** `\u{0AA5}\u{0ACD}\u{200C}\u{0AA5}`: ZWNJ explicit virama
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Gujarati, Rendering Behavior (the Devanagari rules of 12.1). **FLORES-200.** `virama-joiner`: 0 of 2,009 Gujarati sentences; this sequence: none.
- **I14n** `\u{0AA5}\u{200C}\u{0AA5}`: ZWNJ between consonants without a virama, near miss of I14
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.

### Oriya

- **I15** `\u{0B19}\u{200D}\u{0B4D}\u{0B15}`: NGA ZWJ VIRAMA KA: final half-form
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari, Figure 12-7. **FLORES-200.** `virama-joiner`: 248 of 2,009 Oriya sentences; this sequence: none.
- **I15n** `\u{0B19}\u{200D}\u{0B15}`: ZWJ between consonants, no virama follows, near miss of I15
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I16** `\u{0B13}\u{200D}\u{0B01}`: O ZWJ candrabindu: om ligature requested
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `indic-ligature-control`: a ZWJ or ZWNJ that requests or blocks a documented Bengali, Oriya or Marathi ligature. **Source.** [TUS 12.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Oriya, Table 12-27. **FLORES-200.** `indic-ligature-control`: 0 of 2,009 Oriya sentences; this sequence: none.
- **I16n** `\u{0B13}\u{200D}\u{0B02}`: O ZWJ anusvara, near miss of I16
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I17** `\u{0B13}\u{200C}\u{0B01}`: O ZWNJ candrabindu: om ligature blocked
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `indic-ligature-control`: a ZWJ or ZWNJ that requests or blocks a documented Bengali, Oriya or Marathi ligature. **Source.** [TUS 12.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Oriya, Table 12-27. **FLORES-200.** `indic-ligature-control`: 0 of 2,009 Oriya sentences; this sequence: none.
- **I17n** `\u{0B13}\u{200C}`: O ZWNJ at the end of the text, near miss of I17
  - **Presets.** `prose@1`: Removes U+200C (`paste-debris@1`). `label@1`: Removes U+200C (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I40** `\u{0B15}\u{0B2E}\u{0B4D}\u{200C} \u{0B15}`: ZWNJ after a virama at the end of a word, removed as debris (FLORES-200 pattern; the same word in CLDR)
  - **Presets.** `prose@1`: Removes U+200C (`paste-debris@1`). `label@1`: Removes U+200C (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Notes: non-joiner at a word boundary.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** NLCI WinScript and Malar keyboards delete it before a space or punctuation; [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari, Dead Consonants. **FLORES-200.** this sequence: 54 (ory_Orya 54).

### Tamil

- **I18** `\u{0B95}\u{0BCD}\u{200C}\u{0BB7}`: ZWNJ after pulli in k.ssa
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.6](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Tamil, Virama, Figure 12-15. **FLORES-200.** `virama-joiner`: 0 of 2,009 Tamil sentences; this sequence: none.
- **I18n** `\u{0B95}\u{200C}\u{0BB7}`: ZWNJ between consonants without a pulli, near miss of I18
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **X18** `\u{0B9F}\u{0BCD}\u{200C}\u{0B9F}`: ZWNJ after pulli outside k.ssa and shrii
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Not a documented use. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.6](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Tamil, Virama (documents it only for k.ssa and shrii). **FLORES-200.** `virama-joiner`: 0 of 2,009 Tamil sentences; this sequence: none.

### Telugu

- **I19** `\u{0C15}\u{0C4D}\u{200C}\u{0C15}`: ZWNJ prevents subscript kka
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.7](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Telugu, Rendering Behavior. **FLORES-200.** `virama-joiner`: 284 of 2,009 Telugu sentences; this sequence: 40 (tel_Telu 40).
- **I19n** `\u{0C15}\u{200C}\u{0C15}`: ZWNJ between consonants without a virama, near miss of I19
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I20** `\u{0C30}\u{0C4D}\u{200D}\u{0C2E}`: RA VIRAMA ZWJ MA: explicit reph
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.7](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Telugu, Reph. **FLORES-200.** `virama-joiner`: 284 of 2,009 Telugu sentences; this sequence: none.
- **I20n** `\u{0C30}\u{200D}\u{0C2E}`: ZWJ between consonants, no virama, near miss of I20 and I21
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I21** `\u{0C30}\u{200D}\u{0C4D}\u{0C2E}`: RA ZWJ VIRAMA MA: no reph
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.7](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Telugu, Reph. **FLORES-200.** `virama-joiner`: 284 of 2,009 Telugu sentences; this sequence: none.
- **I35** `\u{0C38}\u{0C4D}\u{200B}\u{0C32}\u{0C4B}`: ZWSP between virama and letter, before a suffix (FLORES-200 pattern)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: spelling with an unresolved joiner.
  - **Evidence.** Observed usage. **Implemented context.** None. **Source.** No primary source found; [TUS 12.7](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) gives ZWNJ, not ZWSP, for a visible virama. **FLORES-200.** this sequence: 17 (tel_Telu 17).
- **I46** `\u{0C38}\u{0C4D}\u{200B} \u{0C32}\u{0C4B}`: ZWSP between a virama and a space, near miss of I35
  - **Presets.** `prose@1`: Removes U+200B (`paste-debris@1`). `label@1`: Removes U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: hidden spacing.
- **I41** `\u{0C07}\u{0C2E}\u{0C46}\u{0C2F}\u{0C3F}\u{0C32}\u{0C4D}\u{200C} \u{0C15}`: ZWNJ after a virama at the end of a word, before a space, removed as debris (FLORES-200 pattern; the same word in Wikipedia)
  - **Presets.** `prose@1`: Removes U+200C (`paste-debris@1`). `label@1`: Removes U+200C (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Notes: non-joiner at a word boundary.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** NLCI WinScript and Malar keyboards delete it before a space or punctuation; [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari, Dead Consonants. **FLORES-200.** this sequence: 16 (tel_Telu 16).

### Kannada

- **I22** `\u{0CB0}\u{200D}\u{0CCD}\u{0C95}`: RA ZWJ VIRAMA KA
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.8](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Kannada, Consonant Clusters Involving RA. **FLORES-200.** `virama-joiner`: 481 of 2,009 Kannada sentences; this sequence: none.
- **I22n** `\u{0CB0}\u{200D}\u{0C95}`: ZWJ between consonants, no virama, near miss of I22
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I33** `\u{0CB8}\u{0CCD}\u{200D}\u{200C}\u{0C97}`: VIRAMA ZWJ ZWNJ before a letter (FLORES-200 pattern, also in Kannada Wikipedia)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: spelling with an unresolved joiner.
  - **Evidence.** Observed usage. **Implemented context.** None. **Source.** No primary source found. **FLORES-200.** this sequence: 36 (kan_Knda 36).
- **I38** `\u{0C86}\u{0CAB}\u{0CCD}\u{200C} \u{0C95}`: ZWNJ after a virama at the end of a word, removed as debris, af (FLORES-200 pattern; the same word in LibreOffice, GNOME, Signal and Wikipedia)
  - **Presets.** `prose@1`: Removes U+200C (`paste-debris@1`). `label@1`: Removes U+200C (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Notes: non-joiner at a word boundary.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** NLCI WinScript and Malar keyboards delete it before a space or punctuation; [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari, Dead Consonants. **FLORES-200.** this sequence: 103 (kan_Knda 103).
- **I45** `\u{0C95}\u{0CBE}\u{200C} \u{0C95}`: ZWNJ at the end of a word after a vowel sign, no virama, near miss of I38
  - **Presets.** `prose@1`: Removes U+200C (`paste-debris@1`). `label@1`: Removes U+200C (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.

### Malayalam

- **I23** `\u{0D15}\u{0D4D}\u{200C}\u{0D30}`: C1 VIRAMA ZWNJ C2 visible candrakkala k.ra
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Malayalam, Table 12-39. **FLORES-200.** `virama-joiner`: 407 of 2,009 Malayalam sentences; this sequence: none.
- **I23n** `\u{0D15}\u{200C}\u{0D30}`: ZWNJ between consonants, no virama, near miss of I23, I24 and I25
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I24** `\u{0D15}\u{200D}\u{0D4D}\u{0D30}`: C1 ZWJ VIRAMA C2 traditional ligature k.ra
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Malayalam, Table 12-39. **FLORES-200.** `virama-joiner`: 407 of 2,009 Malayalam sentences; this sequence: none.
- **I25** `\u{0D15}\u{200C}\u{0D4D}\u{0D30}`: C1 ZWNJ VIRAMA C2 reformed open form k.ra
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Malayalam, Table 12-39. **FLORES-200.** `virama-joiner`: 407 of 2,009 Malayalam sentences; this sequence: none.
- **I26** `\u{0D05}\u{0D35}\u{0D28}\u{0D4D}\u{200D}`: legacy chillu n avan (pre-5.1)
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Malayalam, Legacy Chillu Sequences, Table 12-43. **FLORES-200.** `virama-joiner`: 407 of 2,009 Malayalam sentences; this sequence: 96 (mal_Mlym 96).
- **I26n** `\u{0D05}\u{0D35}\u{0D28}\u{200D}`: ZWJ after a consonant at a word end, no virama, near miss of I26 and I27
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I27** `\u{0D0E}\u{0D28}\u{0D4D}\u{200D}\u{0D31}\u{0D46}`: legacy nta na VIRAMA ZWJ rra
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 12.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Malayalam, Legacy Representations of Conjunct nta. **FLORES-200.** `virama-joiner`: 407 of 2,009 Malayalam sentences; this sequence: 23 (mal_Mlym 23).
- **I34** `\u{0D2B}\u{0D7D}\u{200C}\u{0D17}`: chillu ZWNJ letter (FLORES-200 pattern, also in Malayalam Wikipedia)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: spelling with an unresolved joiner.
  - **Evidence.** Observed usage. **Implemented context.** None. **Source.** No primary source found. **FLORES-200.** this sequence: 1 (mal_Mlym 1).
- **I39** `\u{0D0E}\u{0D28}\u{0D4D}\u{0D28}\u{0D3E}\u{0D23}\u{0D4D}\u{200C} \u{0D15}`: ZWNJ after a virama at the end of a word, removed as debris, ennanu (FLORES-200 pattern; the same word in Firefox, MediaWiki and Wikipedia)
  - **Presets.** `prose@1`: Removes U+200C (`paste-debris@1`). `label@1`: Removes U+200C (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Notes: non-joiner at a word boundary.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** NLCI WinScript and Malar keyboards delete it before a space or punctuation; [TUS 12.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/) Devanagari, Dead Consonants. **FLORES-200.** this sequence: 36 (mal_Mlym 36).
- **I42** `\u{0D2E}\u{0D41}\u{0D24}\u{0D7D}\u{200C} \u{0D15}`: ZWNJ after a chillu at the end of a word (FLORES-200 pattern)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: spelling with an unresolved joiner.
  - **Evidence.** Observed usage. **Implemented context.** None. **Source.** No primary source found. **FLORES-200.** this sequence: 5 (mal_Mlym 5).

### Sinhala

- **I28** `\u{0DC1}\u{0DCA}\u{200D}\u{0DBB}\u{0DD3} \u{0DBD}\u{0D82}\u{0D9A}\u{0DCF}`: rakaransaya in Sri (Sri Lanka)
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 13.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Sinhala, Table 13-3. **FLORES-200.** `virama-joiner`: 1,336 of 2,009 Sinhala sentences; this sequence: 1,057 (sin_Sinh 1,057).
- **I28n** `\u{0DC1}\u{200D}\u{0DBB}`: ZWJ between consonants, no al-lakuna, near miss of I28 to I31
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **I29** `\u{0DC3}\u{0DAD}\u{0DCA}\u{200D}\u{0DBA}`: yansaya satya
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 13.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Sinhala, Table 13-3. **FLORES-200.** `virama-joiner`: 1,336 of 2,009 Sinhala sentences; this sequence: 661 (sin_Sinh 661).
- **I30** `\u{0D9A}\u{0DBB}\u{0DCA}\u{200D}\u{0DB8}`: repaya karma
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 13.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Sinhala, Table 13-3. **FLORES-200.** `virama-joiner`: 1,336 of 2,009 Sinhala sentences; this sequence: 1 (sin_Sinh 1).
- **I31** `\u{0DAF}\u{200D}\u{0DCA}\u{0DB0}`: touching conjunct d ZWJ al-lakuna dha
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `virama-joiner`: a ZWJ or ZWNJ directly after a virama, or a Bengali ZWJ before the virama. **Source.** [TUS 13.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Sinhala, Virama and Consonant Forms. **FLORES-200.** `virama-joiner`: 1,336 of 2,009 Sinhala sentences; this sequence: none.
- **I43** `\u{0DB1}\u{0DD0}\u{200C}\u{200C}\u{0D9F}\u{0DD9}\u{0DB1}\u{0DC4}\u{0DD2}\u{0DBB}`: two ZWNJ after a vowel sign, before a consonant (FLORES-200 sin_Sinh dev 428)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: spelling with an unresolved joiner.
  - **Evidence.** Observed usage. **Implemented context.** None. **Source.** No primary source found; SLS 1134 uses ZWNJ only for stand-alone vowel signs, yansaya and repaya. **FLORES-200.** this sequence: 2 (sin_Sinh 2).

### Thai

- **S1** `\u{0E15}\u{0E32}\u{200B}\u{0E01}\u{0E25}\u{0E21}`: ZWSP word break
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `word-break-zwsp`: the first ZWSP between two Southeast Asian letters, or between two Japanese letters one of them kana. **Source.** [TUS 16.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Thai, Spacing. **FLORES-200.** `word-break-zwsp`: 5 of 2,009 Thai sentences; this sequence: none.
- **S1n** `\u{0E15}\u{0E32}\u{200B} \u{0E01}`: ZWSP before a space, near miss of S1 to S4
  - **Presets.** `prose@1`: Removes U+200B (`paste-debris@1`). `label@1`: Removes U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: hidden spacing.
- **S9** `\u{0E15}\u{0E32}\u{2060}\u{0E01}\u{0E25}\u{0E21}`: WJ suppresses a break inside a word
  - **Presets.** `prose@1`: Passes. `label@1`: Removes U+2060 (`word-joiners@1`). `source@1`: Refuses (`word-joiners@1`). Review: Notes: word joiner.
  - **Evidence.** Documented spelling. **Implemented context.** `word-joiners@1`: a WJ between two visible characters, or both WJs bracketing a thin space. **Source.** [TUS 23.2.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Line and Word Breaking, Word Joiner (any script). **FLORES-200.** `word-joiners@1`: 0 of 2,009 Thai sentences; this sequence: none.
- **S9n** `\u{0E15}\u{0E32}\u{2060} \u{0E01}`: WJ before a space, near miss of S9
  - **Presets.** `prose@1`: Removes U+2060 (`paste-debris@1`). `label@1`: Removes U+2060 (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **X2** `\u{0E15}\u{0E32}\u{200B}\u{200B}\u{0E01}\u{0E25}\u{0E21}`: Doubled ZWSP between Thai words: one break kept
  - **Presets.** `prose@1`: Removes U+200B (`paste-debris@1`). `label@1`: Removes U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: hidden spacing.
  - **Evidence.** Not a documented use. **Implemented context.** `word-break-zwsp`: the first ZWSP between two Southeast Asian letters, or between two Japanese letters one of them kana; none for the others. **Source.** [TUS 16.1](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Thai, Spacing (one break). **FLORES-200.** `word-break-zwsp`: 5 of 2,009 Thai sentences; this sequence: none.

### Lao

- **S2** `\u{0E9E}\u{0EB2}\u{0EAA}\u{0EB2}\u{200B}\u{0EA5}\u{0EB2}\u{0EA7}`: ZWSP word break
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `word-break-zwsp`: the first ZWSP between two Southeast Asian letters, or between two Japanese letters one of them kana. **Source.** [TUS 16.2](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Lao, Spacing. **FLORES-200.** `word-break-zwsp`: 1 of 2,009 Lao sentences; this sequence: none.

### Khmer

- **S3** `\u{1797}\u{17B6}\u{179F}\u{17B6}\u{200B}\u{1781}\u{17D2}\u{1798}\u{17C2}\u{179A}`: ZWSP word break
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `word-break-zwsp`: the first ZWSP between two Southeast Asian letters, or between two Japanese letters one of them kana. **Source.** [TUS 16.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Khmer, Spacing. **FLORES-200.** `word-break-zwsp`: 1,299 of 2,009 Khmer sentences; this sequence: 13 (khm_Khmr 13).
- **S5** `\u{1794}\u{200C}\u{17CA}\u{17B8}\u{1799}\u{17C2}\u{179A}`: ZWNJ keeps triisap superscript, beer
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Documented spelling; its context is not implemented yet. **Implemented context.** None. **Source.** [TUS 16.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Khmer, Consonant Shifters. **FLORES-200.** this sequence: none.
- **S5n** `\u{1794}\u{200C}\u{1780}`: ZWNJ between two consonants, near miss of S5, S5b, S7 and S8
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **S5b** `\u{1794}\u{17CA}\u{200C}\u{17B8}\u{1799}\u{17C2}\u{179A}`: ZWNJ after triisap on BA, where triisap does not shift
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [UTN #61](https://www.unicode.org/notes/tn61/tn61-2.html) Consonant Shifters (technical note, not normative). **FLORES-200.** this sequence: none.
- **S6** `\u{1794}\u{17D2}\u{179A}\u{178F}\u{17BA}\u{1784}\u{17A2}\u{200C}\u{17CA}\u{17B9}\u{17C7}`: ZWNJ keeps triisap superscript, word end (urgent)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Documented spelling; its context is not implemented yet. **Implemented context.** None. **Source.** [TUS 16.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Khmer, Consonant Shifters. **FLORES-200.** this sequence: none.
- **S6n** `\u{1784}\u{17A2}\u{200C} \u{1780}`: ZWNJ at a word end before a space, near miss of S6
  - **Presets.** `prose@1`: Removes U+200C (`paste-debris@1`). `label@1`: Removes U+200C (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **S7** `\u{179C}\u{200C}\u{17B7}\u{1791}\u{17BC}`: ZWNJ blocks muul ligature vo+i
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Documented spelling; its context is not implemented yet. **Implemented context.** None. **Source.** [TUS 16.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Khmer, Ligature Control, Figure 16-4. **FLORES-200.** this sequence: none.
- **S8** `\u{179C}\u{200D}\u{17B7}\u{1791}\u{17BC}`: ZWJ requests muul ligature vo+i
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Documented spelling; its context is not implemented yet. **Implemented context.** None. **Source.** [TUS 16.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Khmer, Ligature Control, Figure 16-4. **FLORES-200.** this sequence: none.
- **S10** `\u{1780}\u{17B6}\u{200D}\u{17D2}\u{1799}`: ZWJ marks final coeng (Middle Khmer)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Documented spelling; its context is not implemented yet. **Implemented context.** None. **Source.** [UTN #61](https://www.unicode.org/notes/tn61/tn61-2.html) final coeng (technical note, not normative). **FLORES-200.** this sequence: none.
- **S10n** `\u{1780}\u{17B6}\u{200D}\u{1799}`: ZWJ between a vowel sign and a consonant, no coeng, near miss of S10
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **S11** `\u{1797}\u{17B6}\u{179F}\u{17B6}\u{200B}\u{200B}\u{1781}\u{17D2}\u{1798}\u{17C2}\u{179A}`: doubled ZWSP between words: one break kept
  - **Presets.** `prose@1`: Removes U+200B (`paste-debris@1`). `label@1`: Removes U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: hidden spacing.
  - **Evidence.** Documented spelling. **Implemented context.** `word-break-zwsp`: the first ZWSP between two Southeast Asian letters, or between two Japanese letters one of them kana; none for the others. **Source.** [TUS 16.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Khmer, Spacing (one break); the doubled form is a FLORES-200 khm_Khmr pattern. **FLORES-200.** `word-break-zwsp`: 1,299 of 2,009 Khmer sentences; this sequence: none.
- **S11n** `\u{1797}\u{17B6}\u{179F}\u{17B6}\u{200B}\u{200B} \u{1781}`: doubled ZWSP before a space, near miss of S11
  - **Presets.** `prose@1`: Removes 2 U+200B (`paste-debris@1`). `label@1`: Removes 2 U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: hidden spacing.
- **S11t** `\u{1797}\u{17B6}\u{200B}\u{200B}\u{200B}\u{1781}`: three ZWSP between words: one break kept, near miss of S11
  - **Presets.** `prose@1`: Removes 2 U+200B (`paste-debris@1`). `label@1`: Removes 2 U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: hidden spacing.
- **S11f** `\u{1797}\u{17B6}\u{200B}\u{FEFF}\u{200B}\u{1781}`: ZWSP, BOM, ZWSP between words: the BOM inside the text stays to be judged, near miss of S11
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: byte-order mark inside text, hidden spacing.
- **S11w** `\u{1797}\u{17B6}\u{2060}\u{200B}\u{200B}\u{1781}`: a WJ between letters joined by a ZWSP run: the word joiner goes, one break kept, near miss of S11
  - **Presets.** `prose@1`: Removes U+200B and U+2060 (`paste-debris@1`). `label@1`: Removes U+200B and U+2060 (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner, hidden spacing.
- **X10** `\u{1780}\u{17B4}\u{1781}`: Khmer inherent vowel U+17B4
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 16.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Khmer, Characters Whose Use Is Discouraged. **FLORES-200.** this sequence: none.

### Myanmar

- **S4** `\u{1019}\u{103C}\u{1014}\u{103A}\u{1019}\u{102C}\u{200B}\u{1018}\u{102C}\u{101E}\u{102C}`: ZWSP word break
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `word-break-zwsp`: the first ZWSP between two Southeast Asian letters, or between two Japanese letters one of them kana. **Source.** [TUS 16.3](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-16/) Myanmar, Spacing. **FLORES-200.** `word-break-zwsp`: 30 of 4,018 Myanmar sentences; this sequence: none.

## Other writing systems and emoji

### Mongolian

- **M1** `\u{182C}\u{1820}\u{1828}\u{180E}\u{1820}`: MVS before final a: qana tent wall
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `vowel-separator`: an MVS between a Hudum letter, optionally with a free variation selector, and a word-final a or e. **Source.** [TUS 13.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Mongolian, Figure 13-10. **FLORES-200.** No Mongolian-script text.
- **M1n** `\u{182C}\u{1820}\u{1828}\u{180E}\u{1820}\u{1828}`: MVS before an a that does not end the word, near miss of M1
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
- **M1d** `\u{182C}\u{1820}\u{1828}\u{180E}\u{180E}\u{1820}`: two MVS before a final a, near miss of M1
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
- **M1t** `\u{1844}\u{1848}\u{180E}\u{1820}`: MVS after a Todo letter before a final a: TUS 13.5 limits the separated vowel to Hudum and Hudum Ali Gali, near miss of M1
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
- **M1l** `a\u{180E}\u{1820}`: MVS after a Latin letter before a final a, near miss of M1
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
- **M1v** `\u{182C}\u{1820}\u{1828}\u{180B}\u{180E}\u{1820} \u{1828}`: MVS after a letter with a free variation selector, before a final a and a space
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `registered-variation`: a variation selector directly after its registered base; `vowel-separator`: an MVS between a Hudum letter, optionally with a free variation selector, and a word-final a or e. **Source.** [TUS 13.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Mongolian, Figure 13-10 and Free Variation Selectors; [StandardizedVariants.txt](../../bounded-unicode/tools/ucd-18.0.0/StandardizedVariants.txt) 1828 180B. **FLORES-200.** No Mongolian-script text.
- **M2** `\u{182E}\u{1823}\u{1829}\u{182D}\u{1823}\u{182F}\u{180E}\u{1824}\u{1828}`: MVS before separated suffix
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
  - **Evidence.** Documented spelling; its context is not implemented yet. **Implemented context.** None. **Source.** [TUS 13.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Mongolian, Special Shaping for Separated Suffixes. **FLORES-200.** No Mongolian-script text.
- **X15** `a\u{180E}b`: MVS between two Latin letters
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: invisible character.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 13.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Mongolian, Special Shaping for Separated Suffixes. **FLORES-200.** No Mongolian-script text.
- **M3** `\u{182D}\u{180B}\u{1820}\u{182F}`: FVS1 undotted ga in gal
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `registered-variation`: a variation selector directly after its registered base. **Source.** [TUS 13.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Mongolian, Figure 13-8; [StandardizedVariants.txt](../../bounded-unicode/tools/ucd-18.0.0/StandardizedVariants.txt). **FLORES-200.** No Mongolian-script text.
- **X4** `a\u{180B}`: FVS after a base with no registered variant
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unexplained variation selectors.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 13.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Mongolian, Free Variation Selectors. **FLORES-200.** No Mongolian-script text.
- **M4** `\u{182C}\u{180F}\u{1820}`: FVS4 fifth form of qa
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `registered-variation`: a variation selector directly after its registered base. **Source.** [StandardizedVariants.txt](../../bounded-unicode/tools/ucd-18.0.0/StandardizedVariants.txt) 182C 180F. **FLORES-200.** No Mongolian-script text.
- **M5** `\u{1820}\u{200D}`: ZWJ after a: initial form
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `joining-form-zwj`: a ZWJ after a dual-joining letter at a word end, or before a right-joining Arabic letter at a word start. **Source.** [TUS 13.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Mongolian, Cursive Joining. **FLORES-200.** No Mongolian-script text.
- **M5n** `\u{1820}\u{200D}\u{1828}`: ZWJ between two letters that join anyway, where it changes nothing, near miss of M5
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
- **M6** `\u{200D}\u{1820}`: ZWJ before a: final form
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Documented spelling; its context is not implemented yet. **Implemented context.** None. **Source.** [TUS 13.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Mongolian, Cursive Joining. **FLORES-200.** No Mongolian-script text.
- **M7** `\u{200D}\u{1820}\u{200D}`: ZWJ a ZWJ: medial form
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Documented spelling; its context is not implemented yet. **Implemented context.** `joining-form-zwj`: a ZWJ after a dual-joining letter at a word end, or before a right-joining Arabic letter at a word start; none for the others. **Source.** [TUS 13.5](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-13/) Mongolian, Cursive Joining. **FLORES-200.** No Mongolian-script text.

### Syriac

- **R1** `\u{0723}\u{200C}\u{0710}`: ZWNJ after semkath: right-joining form
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `joining-zwnj`: a ZWNJ between two letters of one cursive script, or after an Arabic-script digit before a letter. **Source.** [TUS 9.3](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-9/) Syriac, Semkath. **FLORES-200.** No Syriac text.
- **R1n** `\u{0723}\u{200C}a`: ZWNJ between a Syriac and a Latin letter, near miss of R1
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.

### Tifinagh

- **R2** `\u{2D4F}\u{200D}\u{2D5C}`: ZWJ: optional bi-consonant ligature
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Documented spelling; its context is not implemented yet. **Implemented context.** None. **Source.** [TUS 19.3](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-19/) Tifinagh, Bi-Consonants. **FLORES-200.** this sequence: none.
- **R2n** `a\u{200D}b`: ZWJ between Latin letters, near miss of R2
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.

### Ol Chiki

- **I36** `\u{1C66}\u{1C69}\u{200C}\u{1C6D}`: ZWNJ between letters inside a word (FLORES-200 pattern)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: spelling with an unresolved joiner.
  - **Evidence.** Observed usage. **Implemented context.** None. **Source.** No primary source found. **FLORES-200.** this sequence: 2 (sat_Olck 2).
- **I37** `\u{1C68}\u{1C6E}\u{1C6D}\u{1C5F}\u{1C5C}\u{200C} \u{1C70}\u{1C69}`: ZWNJ at the end of a word, before a space (FLORES-200 pattern)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: spelling with an unresolved joiner.
  - **Evidence.** Observed usage. **Implemented context.** None. **Source.** No primary source found. **FLORES-200.** this sequence: 1 (sat_Olck 1).
- **I44** `\u{1C60}\u{1C5A}\u{200C} \u{1C60}`: ZWNJ at the end of a word (FLORES-200 pattern; the same word in Firefox)
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: spelling with an unresolved joiner.
  - **Evidence.** Observed usage. **Implemented context.** None. **Source.** No primary source found. **FLORES-200.** this sequence: 3 (sat_Olck 3).

### Emoji

- **E1** `\u{1F469}\u{200D}\u{1F4BB}`: woman technologist
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Notes: emoji.
  - **Evidence.** Documented spelling. **Implemented context.** `emoji-sequence`: a listed emoji spelling or flag, or one U+FE0E or U+FE0F after an emoji. **Source.** [emoji-zwj-sequences.txt](../../bounded-unicode/tools/ucd-18.0.0/emoji-zwj-sequences.txt). **FLORES-200.** `emoji-sequence`: 0 of 409,836 sentences; this sequence: none.
- **X6** `\u{1F469}\u{200C}\u{1F4BB}`: ZWNJ inside emoji ZWJ sequence
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner; notes: emoji.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [emoji-zwj-sequences.txt](../../bounded-unicode/tools/ucd-18.0.0/emoji-zwj-sequences.txt) (no ZWNJ in any sequence). **FLORES-200.** this sequence: none.
- **E2** `\u{1F575}\u{1F3FD}\u{200D}\u{2642}\u{FE0F}`: man detective medium skin
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Notes: emoji.
  - **Evidence.** Documented spelling. **Implemented context.** `emoji-sequence`: a listed emoji spelling or flag, or one U+FE0E or U+FE0F after an emoji. **Source.** [emoji-zwj-sequences.txt](../../bounded-unicode/tools/ucd-18.0.0/emoji-zwj-sequences.txt). **FLORES-200.** `emoji-sequence`: 0 of 409,836 sentences; this sequence: none.
- **X7** `\u{200D}\u{200D}`: Lone and doubled ZWJ
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`blank@1`, `invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unjustified joiner.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** No primary source found. **FLORES-200.** this sequence: 8 (kan_Knda 7, sin_Sinh 1).
- **E3** `\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}`: rainbow flag
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Notes: emoji.
  - **Evidence.** Documented spelling. **Implemented context.** `emoji-sequence`: a listed emoji spelling or flag, or one U+FE0E or U+FE0F after an emoji. **Source.** [emoji-zwj-sequences.txt](../../bounded-unicode/tools/ucd-18.0.0/emoji-zwj-sequences.txt). **FLORES-200.** `emoji-sequence`: 0 of 409,836 sentences; this sequence: none.
- **E4** `\u{1F469}\u{1F3FB}\u{200D}\u{1F9AF}\u{200D}\u{27A1}\u{FE0F}`: woman with white cane facing right: light skin tone
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Notes: emoji.
  - **Evidence.** Documented spelling. **Implemented context.** `emoji-sequence`: a listed emoji spelling or flag, or one U+FE0E or U+FE0F after an emoji. **Source.** [emoji-zwj-sequences.txt](../../bounded-unicode/tools/ucd-18.0.0/emoji-zwj-sequences.txt). **FLORES-200.** `emoji-sequence`: 0 of 409,836 sentences; this sequence: none.
- **E5** `\u{2764}\u{FE0E}`: text-style heart
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes. Review: Nothing.
  - **Evidence.** Documented spelling. **Implemented context.** `emoji-sequence`: a listed emoji spelling or flag, or one U+FE0E or U+FE0F after an emoji. **Source.** [emoji-variation-sequences.txt](../../bounded-unicode/tools/ucd-18.0.0/emoji-variation-sequences.txt). **FLORES-200.** `emoji-sequence`: 0 of 409,836 sentences; this sequence: none.
- **X13** `\u{2764}\u{FE0F}\u{FE0F}`: Two variation selectors stacked
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unexplained variation selectors.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 23.4](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Variation Selectors. **FLORES-200.** this sequence: none.
- **X11** `a\u{E0068}\u{E0069}\u{E007F}`: Tags outside a flag
  - **Presets.** `prose@1`: Refuses (`invisibles@1`, `tag-payloads@1`). `label@1`: Refuses (`invisibles@1`, `tag-payloads@1`). `source@1`: Refuses (`invisibles@1`, `tag-payloads@1`). Review: Warns: hidden tag characters.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [TUS 23.9](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/) Tag Characters; [UTS #51](https://www.unicode.org/reports/tr51/tr51-31.html) Annex C. **FLORES-200.** this sequence: none.
- **X12** `a\u{FE0F}`: VS16 on ASCII letter
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`). Review: Warns: unexplained variation selectors.
  - **Evidence.** Not a documented use. **Implemented context.** None. **Source.** [emoji-variation-sequences.txt](../../bounded-unicode/tools/ucd-18.0.0/emoji-variation-sequences.txt) (no entry for U+0061). **FLORES-200.** this sequence: none.
<!-- END GENERATED: invisibles-by-writing-system -->

## How often each invisible character occurs

Each count is of the 409,836 FLORES-200 sentences that contain the character at least once, and of its occurrences in them. The corpus is edited translation, so it shows what careful writers type, not what copying and pasting leaves behind.

<!-- BEGIN GENERATED: invisibles-per-character -->
| Character | Sentences | Occurrences |
| --- | --- | --- |
| U+200C ZERO WIDTH NON-JOINER | 3,307 | 6,256 |
| U+200D ZERO WIDTH JOINER | 1,868 | 3,512 |
| U+200B ZERO WIDTH SPACE | 1,633 | 19,393 |
| U+00A0 NO-BREAK SPACE | 1,492 | 2,189 |
| U+3000 IDEOGRAPHIC SPACE | 266 | 370 |
| U+2063 INVISIBLE SEPARATOR | 79 | 84 |
| U+200E LEFT-TO-RIGHT MARK | 66 | 91 |
| U+2009 THIN SPACE | 64 | 131 |
| U+202F NARROW NO-BREAK SPACE | 39 | 61 |
| U+00AD SOFT HYPHEN | 12 | 12 |
| U+2060 WORD JOINER | 2 | 2 |
| U+200F RIGHT-TO-LEFT MARK | 1 | 1 |
| U+202A LEFT-TO-RIGHT EMBEDDING | 1 | 1 |
<!-- END GENERATED: invisibles-per-character -->
