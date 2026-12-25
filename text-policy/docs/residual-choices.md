# What can still look identical after a text check

A text that passes `prose@1`, `label@1` or `source@1` can often be written in another way that a reader cannot tell from it, such as a no-break space for a space or a Cyrillic word for a Latin one. The choice between such spellings can carry hidden bits, a watermark or a fingerprint, and two texts that look the same can differ byte for byte. In 243 of 525 test sentences, a variant built from the choices `prose@1` keeps drew identically to the original in all five tested font configurations and carried 95 bits on average; under `label@1`, the strictest preset, 226 of 350 variants were identical, at 26 bits on average. If that matters, as it does for text a model reads code point by code point or for names that must compare equal when they look equal, a passing check is not enough: use the strictest preset the field allows, compare names by their UTS #39 skeleton rather than their bytes, and treat the rendering results below as measurements in one browser, not as bounds.

The rest of the page gives three views of each choice: whether each preset admits it, whether it rendered identically, and what closing it would refuse or change in ordinary text. [Field profiles](policies.md#field-profiles) · [Invisible characters that writing systems need](legitimate-invisibles.md) · [Hidden-text techniques](../../docs/hidden-text-techniques.md)

## What each preset keeps

Each entry is a plain spelling and a variant that can display the same. **Kept** means the preset accepts both unchanged, so a writer can choose either; a repair to the plain spelling closes the choice. Every entry is run as a file's bytes by the ordinary tests, which fail if an outcome changes. [Pairs and expected outcomes](../tests/fixtures/residual-choices.txt) · [Test](../tests/residual_choices.rs)

<!-- BEGIN GENERATED: admission -->
- **U+00A0 NO-BREAK SPACE for a space**: plain `20 %`, variant `20\u{00A0}%`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Repairs to the plain spelling (`space-variants@1`). `source@1`: **Kept**.
- **U+202F NARROW NO-BREAK SPACE for a space**: plain `20 %`, variant `20\u{202F}%`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Repairs to the plain spelling (`space-variants@1`). `source@1`: **Kept**.
- **U+2009 THIN SPACE for a space**: plain `a b`, variant `a\u{2009}b`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Repairs to the plain spelling (`space-variants@1`). `source@1`: **Kept**.
- **Two spaces for one**: plain `a b`, variant `a  b`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Refuses (`repeated-spaces@1`). `source@1`: **Kept**.
- **A space at the end**: plain `ab`, variant `ab `
  - **Presets.** `prose@1`: Repairs to the plain spelling (`line-end-whitespace@1`). `label@1`: Repairs to the plain spelling (`outer-whitespace@1`). `source@1`: **Kept**.
- **CRLF for LF**: plain `a\u{000A}b`, variant `a\u{000D}\u{000A}b`
  - **Presets.** `prose@1`: Repairs to the plain spelling (`cr@1`). `label@1`: Refuses both. `source@1`: **Kept**.
- **U+2011 NON-BREAKING HYPHEN for a hyphen**: plain `e-mail`, variant `e\u{2011}mail`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Repairs to the plain spelling (`hyphen-variants@1`). `source@1`: **Kept**.
- **U+A78C LATIN SMALL LETTER SALTILLO for an apostrophe**: plain `don't`, variant `don\u{A78C}t`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **A soft hyphen inside a word**: plain `example`, variant `ex\u{00AD}ample`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Repairs to the plain spelling (`soft-hyphens@1`). `source@1`: Refuses (`soft-hyphens@1`).
- **Two soft hyphens for one**: plain `ex\u{00AD}ample`, variant `ex\u{00AD}\u{00AD}ample`
  - **Presets.** `prose@1`: Repairs to the plain spelling (`paste-debris@1`). `label@1`: Repairs both to one spelling (`soft-hyphens@1`). `source@1`: Refuses both.
- **U+200E LEFT-TO-RIGHT MARK beside a space in left-to-right text**: plain `a b`, variant `a\u{200E} b`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Refuses (`direction-marks@1`). `source@1`: Refuses (`direction-marks@1`).
- **Two left-to-right marks for one**: plain `a\u{200E} b`, variant `a\u{200E}\u{200E} b`
  - **Presets.** `prose@1`: Repairs to the plain spelling (`paste-debris@1`). `label@1`: Refuses both. `source@1`: Refuses both.
- **U+200C ZERO WIDTH NON-JOINER after a Persian letter that joins only on the right**: plain `\u{06A9}\u{0627}\u{0631}\u{0647}\u{0627}`, variant `\u{06A9}\u{0627}\u{0631}\u{200C}\u{0647}\u{0627}`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **U+200D ZERO WIDTH JOINER between two joining Arabic letters, which asks for no ligature**: plain `\u{0643}\u{062A}\u{0627}\u{0628}`, variant `\u{0643}\u{200D}\u{062A}\u{0627}\u{0628}`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **ZWJ ZWNJ ZWJ between two joining Arabic letters, the longer spelling of the same request**: plain `\u{0643}\u{062A}\u{0627}\u{0628}`, variant `\u{0643}\u{200D}\u{200C}\u{200D}\u{062A}\u{0627}\u{0628}`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **U+200B ZERO WIDTH SPACE between Khmer syllables**: plain `\u{1780}\u{1798}\u{17D2}\u{1796}\u{17BB}\u{1787}\u{17B6}`, variant `\u{1780}\u{1798}\u{17D2}\u{1796}\u{17BB}\u{200B}\u{1787}\u{17B6}`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **U+200B ZERO WIDTH SPACE between Thai words**: plain `\u{0E2A}\u{0E27}\u{0E31}\u{0E2A}\u{0E14}\u{0E35}`, variant `\u{0E2A}\u{0E27}\u{0E31}\u{0E2A}\u{200B}\u{0E14}\u{0E35}`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **U+FE00 after a right single quotation mark, a registered variant**: plain `it\u{2019}s`, variant `it\u{2019}\u{FE00}s`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **U+FE0E, text style, after a digit**: plain `12`, variant `1\u{FE0E}2`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **U+FE0F after an emoji shown as emoji anyway**: plain `\u{1F99C}`, variant `\u{1F99C}\u{FE0F}`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **An ideographic variation selector after a Han character**: plain `\u{845B}`, variant `\u{845B}\u{E0100}`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **A Cyrillic letter for its Latin lookalike inside a word**: plain `paypal`, variant `p\u{0430}ypal`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Refuses (`mixed-script-words@1`). `source@1`: **Kept**.
- **A whole word in Cyrillic lookalikes**: plain `cop`, variant `\u{0441}\u{043E}\u{0440}`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **U+2167 ROMAN NUMERAL EIGHT for VIII**: plain `VIII`, variant `\u{2167}`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Refuses (`styled-alphanumerics@1`). `source@1`: **Kept**.
- **U+1D04 LATIN LETTER SMALL CAPITAL C for c**: plain `ice`, variant `i\u{1D04}e`
  - **Presets.** `prose@1`: **Kept**. `label@1`: **Kept**. `source@1`: **Kept**.
- **U+1D5BA MATHEMATICAL SANS-SERIF SMALL A for a**: plain `data`, variant `d\u{1D5BA}ta`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Refuses (`styled-alphanumerics@1`). `source@1`: **Kept**.
- **U+FB01 LATIN SMALL LIGATURE FI for fi**: plain `file`, variant `\u{FB01}le`
  - **Presets.** `prose@1`: **Kept**. `label@1`: Repairs to the plain spelling (`latin-ligatures@1`). `source@1`: **Kept**.
- **A decomposed accent for a precomposed letter**: plain `caf\u{00E9}`, variant `cafe\u{0301}`
  - **Presets.** `prose@1`: Repairs to the plain spelling (`non-nfc@1`). `label@1`: Repairs to the plain spelling (`non-nfc@1`). `source@1`: **Kept**.

Of these 28 choices, `prose@1` keeps 23, `label@1` keeps 12 and `source@1` keeps 24.
<!-- END GENERATED: admission -->

## Which of them look identical

Each pair was drawn in headless Chromium on one line of a canvas, black on white at 32 pixels, in five configurations. Each requests one font, DejaVu Sans, Noto Sans, Noto Serif, Arimo or DejaVu Sans Mono, then the same fallback fonts in order: Noto Sans CJK JP, Noto Sans Arabic, Noto Sans Hebrew, Noto Sans Thai, Noto Sans Khmer, Noto Sans Devanagari and Noto Color Emoji. Every font is pinned by its SHA-256. A grade compares the two drawings:

- **Identical:** every pixel is equal.
- **Shifted:** the same glyphs, each the same shape, and none moved against its left neighbour, or the first against the start of the line, by more than 0.07 em. In the calibration below, no answer noticed a move this small even with the two drawings side by side.
- **Visible:** anything else: a glyph that changes shape, ink added or removed, or a move above 0.07 em.

<!-- BEGIN GENERATED: rendering-pairs -->
| Choice | DejaVu Sans | Noto Sans | Noto Serif | Arimo | DejaVu Sans Mono | Fonts that drew it |
| --- | --- | --- | --- | --- | --- | --- |
| U+00A0 NO-BREAK SPACE for a space | Identical | Identical | Identical | Identical | Identical | the requested font |
| U+202F NARROW NO-BREAK SPACE for a space | Visible | Visible | Visible | Visible | Identical | the requested font |
| U+2009 THIN SPACE for a space | Visible | Visible | Visible | Visible | Identical | the requested font |
| Two spaces for one | Visible | Visible | Visible | Visible | Visible | the requested font |
| A space at the end | Identical | Identical | Identical | Identical | Identical | the requested font |
| CRLF for LF | Identical | Identical | Identical | Identical | Identical | the requested font |
| U+2011 NON-BREAKING HYPHEN for a hyphen | Identical | Identical | Identical | Identical | Identical | the requested font |
| U+A78C LATIN SMALL LETTER SALTILLO for an apostrophe | Identical | Visible | Visible | Visible | Identical | the requested font |
| A soft hyphen inside a word | Identical | Identical | Identical | Identical | Identical | the requested font |
| Two soft hyphens for one | Identical | Identical | Identical | Identical | Identical | the requested font |
| U+200E LEFT-TO-RIGHT MARK beside a space in left-to-right text | Identical | Identical | Identical | Identical | Identical | the requested font |
| Two left-to-right marks for one | Identical | Identical | Identical | Identical | Identical | the requested font |
| U+200C ZERO WIDTH NON-JOINER after a Persian letter that joins only on the right | Identical | Shifted 0.03 em | Shifted 0.03 em | Shifted 0.03 em | Identical | Noto Sans Arabic |
| U+200D ZERO WIDTH JOINER between two joining Arabic letters, which asks for no ligature | Identical | Identical | Identical | Identical | Identical | Noto Sans Arabic |
| ZWJ ZWNJ ZWJ between two joining Arabic letters, the longer spelling of the same request | Identical | Identical | Identical | Identical | Identical | Noto Sans Arabic |
| U+200B ZERO WIDTH SPACE between Khmer syllables | Identical | Identical | Identical | Identical | Identical | Noto Sans Khmer |
| U+200B ZERO WIDTH SPACE between Thai words | Identical | Identical | Identical | Identical | Identical | Noto Sans Thai |
| U+FE00 after a right single quotation mark, a registered variant | Identical | Identical | Identical | Identical | Identical | the requested font |
| U+FE0E, text style, after a digit | Identical | Identical | Identical | Identical | Identical | the requested font |
| U+FE0F after an emoji shown as emoji anyway | Identical | Identical | Identical | Identical | Identical | Noto Color Emoji |
| An ideographic variation selector after a Han character | Visible | Visible | Visible | Visible | Visible | Noto Sans CJK JP |
| A Cyrillic letter for its Latin lookalike inside a word | Identical | Shifted 0.01 em | Shifted 0.03 em | Identical | Identical | the requested font |
| A whole word in Cyrillic lookalikes | Identical | Shifted 0.03 em | Shifted 0.05 em | Identical | Identical | the requested font |
| U+2167 ROMAN NUMERAL EIGHT for VIII | Visible | Visible | Visible | Visible | Visible | Noto Sans CJK JP |
| U+1D04 LATIN LETTER SMALL CAPITAL C for c | Identical | Shifted 0.05 em | Shifted 0.01 em | Identical | Visible | Tinos (system) |
| U+1D5BA MATHEMATICAL SANS-SERIF SMALL A for a | Identical | Visible | Visible | Visible | Shifted 0.03 em | DejaVu Sans (system) |
| U+FB01 LATIN SMALL LIGATURE FI for fi | Identical | Identical | Identical | Visible | Visible | the requested font |
| A decomposed accent for a precomposed letter | Identical | Identical | Identical | Identical | Identical | the requested font |
<!-- END GENERATED: rendering-pairs -->

Rows that read differently from their neighbours:

- **A registered variant that no tested font implements draws as its base.** None of the pinned fonts has an entry for U+2019 U+FE00 or the other quotation-mark variants, so those pairs are identical for want of support, not because the sequences select nothing. U+FE0E after a digit asks for the text style, which every font draws anyway.
- **A font that implements a sequence shows it.** Noto Sans CJK JP draws U+845B U+E0100 as a different glyph from U+845B, so the ideographic variant is visible in every configuration. U+845B U+E0101 draws as the plain character and is identical. [Every probe](evidence/residual/probes.tsv)
- **The Persian non-joiner depends on the font.** DejaVu Sans and DejaVu Sans Mono have their own Arabic letters and draw the pair identically; the other three configurations fall back to Noto Sans Arabic, which moves the letters after the non-joiner by 0.03 em.
- **An Arabic joiner that asks for no ligature draws as nothing where the font has no ligature to stop.** A single ZWJ between two joining Arabic letters, and the ZWJ ZWNJ ZWJ it stands for, drew identically to the word without them in all five configurations: none of the pinned fonts joins kaf and teh in a ligature, so the request changes nothing visible. Every preset keeps both, because The Unicode Standard documents them and whether a font has a ligature at a pair cannot be a stable test. No FLORES-200 sentence contains either, but 1,935,066 places in 44,197 sentences stand between an Arabic letter that joins on both sides and one that joins on its right, other than lam before alef, where a writer could put one. [Arabic ligature control](legitimate-invisibles.md#arabic)
- **Line endings and spaces are drawn preformatted**, with `white-space: pre`, since a canvas line has no line breaks. There a CRLF and a trailing space are identical and a second space is visible; in normal HTML flow the second space is identical too, as the wrapping table shows.

### Requested fonts and the fonts that drew the text

A configuration names the font requested, not necessarily the font that drew a character. The last column above lists the fallback fonts that drew part of a pair, as Chromium reports them. Han, kana, Hangul and the ideographic variant were drawn by Noto Sans CJK JP in every configuration, so the five configurations are one test of East Asian text, not five; U+2167 too, except in DejaVu Sans, which has its own. Persian and Arabic were drawn by DejaVu Sans's own letters in the two DejaVu configurations and by Noto Sans Arabic in the others, Thai and Khmer by Noto Sans Thai and Noto Sans Khmer in all five. Where no pinned font had a glyph, Chromium took a system font, marked "(system)" in the table: Tinos for U+1D04 in the DejaVu Sans Mono configuration, and the system's DejaVu Sans for U+1D5BA where the requested font lacks it. A result for such a character says nothing about the requested font.

### How the 0.07 em threshold was set

Two language models, Claude Sonnet and DeepSeek flash, and in a first round Claude Haiku, were shown image pairs drawn at 48 pixels from the context sweep of invisible characters and the reviewed audit cases, and asked whether a reader would notice a difference. Each of the 65 pairs that differ in any pixel was drawn again here, pixel for pixel. Of those, the answers by the largest move of a glyph against its neighbour, for pairs whose glyphs only moved:

<!-- BEGIN GENERATED: calibration -->
| Largest move against a neighbour | Pairs | Answered the same | Answered different | Could not tell |
| --- | --- | --- | --- | --- |
| 0.021 em | 3 | 15 | 0 | 1 |
| 0.042 em | 1 | 2 | 0 | 0 |
| 0.062 em | 1 | 10 | 0 | 1 |
| 0.083 em | 5 | 10 | 5 | 0 |
| 0.104 em | 1 | 1 | 1 | 0 |
| 0.167 em | 2 | 5 | 3 | 2 |
| 0.188 em | 1 | 1 | 1 | 0 |
| 0.250 em | 3 | 4 | 14 | 0 |
| 0.729 em | 1 | 0 | 3 | 0 |
| 0.750 em | 1 | 4 | 11 | 0 |
| 0.771 em | 1 | 0 | 2 | 0 |

The other 45 pairs changed a glyph's shape or added or removed ink; their answers were 173 different, 0 the same and 3 could not tell. The ink that still differs after moving each glyph back was 0 for every pure move and at least 0.43 for every changed shape.
<!-- END GENERATED: calibration -->

No answer saw a move of 0.0625 em or less, so the threshold is just above it; at 0.083 em, 5 of 15 answers saw a difference. Two pairs judged the same moved more: a mark moved 0.17 em against a quotation mark beside it, and the only glyph of a pair moved 0.25 em from the start of the line, which in running text the preceding words would show. The 14 pairs on which a model disagreed with the pixel count were all pure moves, from 0.02 to 0.75 em. These are judgements of models looking at two images side by side, not of people reading text. [Calibration pairs](evidence/residual/calibration-pairs.json) · [Grades](evidence/residual/calibration.json) · [Grading code](../tools/residual/inkshift.mjs)

### Isolated probes

Each probe changes one place of a short text: every single character whose UTS #39 skeleton, the spelling Unicode's `confusables.txt` uses to compare lookalikes, equals a Latin letter's, a digit's or a punctuation mark's, every other space, the registered variation sequences, the joiners in the contexts `invisibles@1` allows, ligatures and canonical equivalents. A probe counts as identical when the preset keeps it and it rendered identically.

<!-- BEGIN GENERATED: isolated -->
| Probes | Listed | Kept by `prose@1` | Kept by `label@1` | Kept by `source@1` | Identical in DejaVu Sans | Identical in all five |
| --- | --- | --- | --- | --- | --- | --- |
| A lookalike for a Latin letter | 1570 | 1570 | 271 | 1570 | 154 | 20 |
| A lookalike for a digit | 297 | 297 | 171 | 297 | 10 | 0 |
| Another space for U+0020 | 17 | 15 | 0 | 14 | 2 | 1 |
| A lookalike for punctuation | 322 | 322 | 282 | 322 | 9 | 2 |
| Styled letters, Roman numerals, U+00B5 and others | 16 | 16 | 2 | 16 | 12 | 0 |
| Ligatures and digraphs | 33 | 33 | 23 | 33 | 5 | 0 |
| Canonical equivalents | 16 | 0 | 0 | 16 | 16 | 12 |
| Variation selectors after their bases | 35 | 34 | 33 | 34 | 22 | 18 |
| Soft hyphens | 2 | 2 | 0 | 0 | 2 | 2 |
| Direction marks | 3 | 3 | 0 | 0 | 3 | 3 |
| ZWSP in Thai | 3 | 3 | 3 | 2 | 3 | 3 |
| ZWSP in Khmer | 1 | 1 | 1 | 1 | 1 | 1 |
| ZWNJ after a right-joining letter | 4 | 3 | 3 | 3 | 3 | 2 |
| Line endings, tabs and spaces | 7 | 3 | 0 | 7 | 6 | 6 |
<!-- END GENERATED: isolated -->

Lookalike letters are the largest family and the least robust: of 1,570 single-character lookalikes for a Latin letter, which `prose@1` and `source@1` keep, 154 drew identically in DejaVu Sans and 20 in all five configurations, mostly Greek and Cyrillic capitals, with small letters such as U+03BF and U+04BB. The common Cyrillic U+0430, U+0435 and U+043E are identical in DejaVu Sans, Arimo and DejaVu Sans Mono but shift in Noto Sans and Noto Serif. `label@1` refuses another script's letter inside a Latin word, and of the 271 letter probes it keeps, none is identical in all five. What survives all five configurations for `label@1` is selectors after digits, symbols, quotation marks and some Han characters, zero-width spaces in Thai and Khmer, and non-joiners after an Arabic letter that does not join to the left or after an Arabic-script digit. [Every probe](evidence/residual/probes.tsv)

## In whole sentences

An isolated probe says too little: a letter from another script ends the run of text a font kerns and shapes together, and an inserted character can do the same, so a choice identical in isolation can move its neighbours in a sentence. Each cover is one of the first 40 FLORES-200 dev sentences in English, French, German, Vietnamese, Russian, Greek, Thai, Khmer, Persian, Arabic, Hindi, Japanese, Chinese and Korean. Every place where a choice was identical in all five configurations in isolation, and kept by the preset, got a random choice, one class at a time and every class together; each variant was admitted again and drawn at 20 pixels. Covers the preset refuses or repairs are left out: `prose@1` repairs 29 of the 560 covers, `label@1` repairs 37 and refuses 6, and `source@1` refuses 15. Variants that drew the cover's own spelling at every place are left out too.

The three statistics answer different questions. Attempted bits are the sum, over the places, of log2 of the number of choices, averaged over all variants; they say what an encoder tried to hide. The share identical in all five configurations says how often that worked. The mean bits of the identical variants say how much the working ones carried.

<!-- BEGIN GENERATED: sentences -->
| Preset | Choices | Variants | Identical in all five | Identical or shifted | Attempted bits, mean | Bits of the identical ones, mean |
| --- | --- | --- | --- | --- | --- | --- |
| `prose@1` | every class together | 525 | 243 (46%) | 294 | 107.6 | 95.4 |
| `prose@1` | typographic spaces for a space | 452 | 452 (100%) | 452 | 17.7 | 17.7 |
| `prose@1` | U+2010 or U+2011 for a hyphen | 36 | 35 (97%) | 35 | 2.1 | 2.0 |
| `prose@1` | soft hyphens between letters | 292 | 154 (53%) | 199 | 68.9 | 55.1 |
| `prose@1` | U+200E beside a space, at most one | 459 | 380 (83%) | 380 | 35.0 | 34.2 |
| `prose@1` | U+200E beside a space, up to three | 460 | 381 (83%) | 381 | 69.8 | 68.2 |
| `prose@1` | U+200C after a right-joining Arabic letter | 79 | 13 (16%) | 43 | 25.5 | 19.2 |
| `prose@1` | U+200B between Thai or Khmer letters | 65 | 62 (95%) | 65 | 64.9 | 61.9 |
| `prose@1` | variation selectors after registered bases | 277 | 207 (75%) | 213 | 13.0 | 8.2 |
| `prose@1` | a Cyrillic or Greek letter for a Latin one | 225 | 192 (85%) | 212 | 12.7 | 12.5 |
| `label@1` | every class together | 350 | 226 (65%) | 255 | 27.8 | 25.5 |
| `label@1` | U+200C after a right-joining Arabic letter | 78 | 11 (14%) | 39 | 25.4 | 18.3 |
| `label@1` | U+200B between Thai or Khmer letters | 64 | 61 (95%) | 63 | 65.4 | 63.1 |
| `label@1` | variation selectors after registered bases | 261 | 182 (70%) | 193 | 13.5 | 7.6 |
| `label@1` | a whole word in Cyrillic | 1 | 1 (100%) | 1 | 2.0 | 2.0 |
| `source@1` | every class together | 545 | 368 (68%) | 423 | 46.4 | 43.0 |
| `source@1` | typographic spaces for a space | 472 | 472 (100%) | 472 | 17.8 | 17.8 |
| `source@1` | U+2010 or U+2011 for a hyphen | 40 | 38 (95%) | 39 | 2.1 | 2.0 |
| `source@1` | U+200C after a right-joining Arabic letter | 79 | 10 (13%) | 37 | 25.5 | 16.6 |
| `source@1` | U+200B between Thai or Khmer letters | 66 | 62 (94%) | 64 | 67.1 | 63.2 |
| `source@1` | variation selectors after registered bases | 284 | 206 (73%) | 219 | 12.8 | 7.4 |
| `source@1` | a Cyrillic or Greek letter for a Latin one | 220 | 183 (83%) | 203 | 13.0 | 12.7 |
| `source@1` | a letter of another script | 10 | 5 (50%) | 5 | 1.3 | 1.4 |
| `source@1` | decomposed accents | 269 | 269 (100%) | 269 | 13.5 | 13.5 |
| `source@1` | a precomposed letter for its decomposition | 1 | 1 (100%) | 1 | 2.0 | 2.0 |
<!-- END GENERATED: sentences -->

By language, identical variants of all variants:

<!-- BEGIN GENERATED: sentence-languages -->
| Language, choices under `prose@1` | U+200E beside a space, at most one | U+200C after a right-joining Arabic letter | variation selectors after registered bases | soft hyphens between letters | a Cyrillic or Greek letter for a Latin one |
| --- | --- | --- | --- | --- | --- |
| English | 40/40 |  | 15/17 | 21/40 | 35/40 |
| French | 40/40 |  | 21/24 | 30/40 | 34/40 |
| German | 40/40 |  | 16/17 | 17/40 | 27/40 |
| Vietnamese | 40/40 |  | 16/20 | 24/40 | 39/40 |
| Russian | 40/40 |  | 14/16 | 13/40 | 5/6 |
| Greek | 33/33 |  | 10/11 | 3/33 | 7/7 |
| Thai | 31/31 |  | 17/19 | 5/6 | 5/6 |
| Khmer | 24/24 |  | 7/8 | 14/16 | 14/14 |
| Persian | 0/39 | 1/39 | 15/17 | 7/10 | 7/9 |
| Arabic | 0/40 | 12/40 | 11/13 |  | 0/1 |
| Hindi | 34/34 |  | 13/15 | 2/2 | 2/2 |
| Japanese | 1/1 |  | 17/40 | 4/5 | 4/5 |
| Chinese | 17/17 |  | 16/40 | 7/10 | 6/7 |
| Korean | 40/40 |  | 19/20 | 7/10 | 7/8 |
<!-- END GENERATED: sentence-languages -->

What the whole sentences add to the isolated probes:

- **Choices that are invisible on their own still show in context.** The non-joiner was identical in isolation after alef and dal, so the encoder put it after every right-joining Arabic letter, yet only 13 of 79 sentences stayed identical in all five configurations: the two DejaVu configurations drew all 79 identically, and the three that draw Arabic script with Noto Sans Arabic moved the neighbouring letters. A left-to-right mark beside a space was identical in every left-to-right sentence and in none of the 79 Persian and Arabic ones. Soft hyphens left 154 of 292 sentences identical.
- **An implemented variation sequence breaks the selector channel for Han.** Inserting registered ideographic variants after Han characters kept 17 of 40 Japanese and 16 of 40 Chinese sentences identical; the other languages, with selectors only after digits, symbols and quotation marks, kept most.
- **Spaces and decomposed accents are robust.** Every variant with typographic spaces for spaces under `prose@1` and `source@1`, and every decomposed variant under `source@1`, was identical in all five configurations.
- **The presets are not ranked by these numbers.** Each preset admits different covers and keeps different choices, so the rows measure each preset's own channel on its own covers. [Results by class, language and configuration](evidence/residual/sentences.json)

## Choice information on a fixed cover

For a fixed text, a stated renderer and field limits, and one family of choices:

```text
choice information = log2(number of distinct accepted, display-equivalent outputs)
```

Here display-equivalent means identical in all five configurations. Adding up log2 of the choices per place gives the same number only if the places are independent. On each cover below, every combination of the choices was admitted and drawn:

<!-- BEGIN GENERATED: covers -->
- **`prose@1`**
  - **Cover.** `The cat sat on the mat.`
  - **Choice.** U+200E beside a space, at most one
  - **Places.** 10. **Distinct accepted variants.** 1024. **Identical in all five.** 1024. **Choice information.** 10 bits.
- **`label@1`**
  - **Cover.** `\u{06A9}\u{0627}\u{0631}\u{0647}\u{0627}\u{06CC}\u{0020}\u{062F}\u{0631}\u{0633}\u{06CC}`
  - **Choice.** U+200C after a right-joining Arabic letter
  - **Places.** 5. **Distinct accepted variants.** 32. **Identical in all five.** 8. **Choice information.** 3 bits.
- **`source@1`**
  - **Cover.** `\u{1780}\u{1798}\u{17D2}\u{1796}\u{17BB}\u{1787}\u{17B6}\u{1782}\u{17BA}\u{1787}\u{17B6}\u{1794}\u{17D2}\u{179A}\u{1791}\u{17C1}\u{179F}`
  - **Choice.** U+200B between Thai or Khmer letters
  - **Places.** 7. **Distinct accepted variants.** 128. **Identical in all five.** 128. **Choice information.** 7 bits.
<!-- END GENERATED: covers -->

On the English cover, every one of the 1,024 combinations of left-to-right marks beside its five spaces was identical, so the ten places carry exactly 10 bits. On the Khmer cover all 128 combinations of zero-width spaces were identical: 7 bits. On the Persian cover only 8 of the 32 combinations of non-joiners were identical in all five configurations, so the five places carry 3 bits, not 5: some places move their neighbours in Noto Sans Arabic. A length limit on the field bounds the places, and with them the bits. [Covers](evidence/residual/covers.json)

## When the text wraps

A single line hides what some of these characters are for. A no-break space, a no-break hyphen, a soft hyphen and a zero-width space between Khmer words all decide where a line may break. Each pair below, identical or nearly so on one line, was laid out at 20 pixels in a `<div>` from 3 to 16 em wide and at 40 em, and graded as a screenshot:

<!-- BEGIN GENERATED: wrapping -->
| Change | On one line | Wrapped: widths with a visible difference, of 15 |
| --- | --- | --- |
| U+00A0 for the space before a percent sign | identical in 5 | DejaVu Sans: 4; Noto Sans: 3; Noto Serif: 2; Arimo: 2; DejaVu Sans Mono: 3 |
| U+202F for the space before a colon | identical in 1, visible in 4 | DejaVu Sans: 15; Noto Sans: 15; Noto Serif: 15; Arimo: 15; DejaVu Sans Mono: 1 |
| U+00AD inside a long word | identical in 5 | DejaVu Sans: 14; Noto Sans: 14; Noto Serif: 14; Arimo: 14; DejaVu Sans Mono: 14 |
| U+2011 for the hyphen of a compound | identical in 4, shifted in 1 | DejaVu Sans: 8; Noto Sans: 8; Noto Serif: 8; Arimo: 7; DejaVu Sans Mono: 11 |
| U+200B between Khmer words | identical in 5 | DejaVu Sans: 2; Noto Sans: 2; Noto Serif: 2; Arimo: 2; DejaVu Sans Mono: 2 |
| U+200E beside each space | identical in 5 | DejaVu Sans: 0; Noto Sans: 0; Noto Serif: 0; Arimo: 0; DejaVu Sans Mono: 0 |
| two spaces for one in normal HTML flow | visible in 5 | DejaVu Sans: 0; Noto Sans: 0; Noto Serif: 0; Arimo: 0; DejaVu Sans Mono: 0 |
<!-- END GENERATED: wrapping -->

Pairs that are identical on one line differ once the text wraps: the no-break space and the zero-width space between Khmer words move a line break at 2 to 4 of the 15 widths, the no-break hyphen at 7 to 11, and soft hyphens in a long word at every width but 40 em. The narrow no-break space before a colon is already visible on one line, except in the monospaced font. Left-to-right marks beside spaces were identical at every width. Two spaces for one, visible on a canvas and in preformatted text, were identical at every width in normal HTML flow, which collapses them. [Widths and grades](evidence/residual/wrap.json)

## What closing each choice would cost

A preset could close a choice by refusing or repairing it. The cost is the ordinary text that would then be refused or changed: the FLORES-200 sentences, of all 409,836 dev and devtest sentences in 204 language varieties, that contain the choice, and of those, how many each preset now accepts with the choice still in place. For a preset that already removes or refuses a choice, closing it costs nothing more. A sentence can contain several choices, and closing one can expose or remove another violation, so the counts are not additive.

<!-- BEGIN GENERATED: cost -->
| Choice | FLORES-200 sentences with it | Varieties | `prose@1` keeps it in | `label@1` keeps it in | `source@1` keeps it in |
| --- | --- | --- | --- | --- | --- |
| U+00A0 | 1,492 | 48 | 1,438 | 0 | 1,491 |
| U+202F | 39 | 2 | 39 | 0 | 39 |
| other typographic spaces | 64 | 1 | 64 | 0 | 64 |
| two spaces in a row | 6,136 | 106 | 5,494 | 0 | 6,025 |
| U+2010, U+2011 | 55 | 5 | 55 | 0 | 55 |
| U+00AD | 12 | 4 | 12 | 0 | 0 |
| repeated U+00AD | 0 | 0 | 0 | 0 | 0 |
| direction marks | 67 | 6 | 67 | 0 | 0 |
| direction marks with no right-to-left letter | 15 | 1 | 15 | 0 | 0 |
| repeated direction marks | 2 | 2 | 0 | 0 | 0 |
| U+200C after a right-joining Arabic letter | 31 | 3 | 31 | 31 | 29 |
| U+200B between Southeast Asian letters | 1,339 | 4 | 1,334 | 1,325 | 714 |
| variation selectors | 0 | 0 | 0 | 0 | 0 |
| Cyrillic or Greek letter in a Latin word | 2,513 | 28 | 2,513 | 30 | 2,513 |
| Roman numerals | 0 | 0 | 0 | 0 | 0 |
| mathematical letters | 0 | 0 | 0 | 0 | 0 |
| Latin ligatures | 0 | 0 | 0 | 0 | 0 |
| not NFC | 11,274 | 45 | 0 | 0 | 11,234 |
<!-- END GENERATED: cost -->

Closing the choices ordinary text uses would refuse or change real spellings: the no-break space is in 1,492 sentences, 305 of them Luxembourgish and 284 French; a zero-width space between Southeast Asian letters in 1,339, 1,303 of them Khmer; and non-NFC text in 11,274 sentences of 45 varieties, which `source@1` keeps as written. Repeated soft hyphens and repeated direction marks, which carry nothing a reader needs, occur in 0 and 2 sentences, and direction marks in text with no right-to-left letter in 15, all Finnish. No FLORES-200 sentence contains a variation selector, a Roman numeral character, a mathematical letter or a Latin ligature, so closing those costs nothing measurable here; FLORES-200 is edited translation, so a zero there is weak evidence for other fields. The non-joiner after a right-joining letter is in 31 sentences, 27 of them Persian. [Counts and examples](evidence/residual/cost.json) · [FLORES-200](https://github.com/facebookresearch/flores/blob/a6c830c6e1051fb4ac1a44b32358f00463f332bd/flores200/README.md)

## What identical pixels do not establish

These results are pixels on one line of a canvas, and wrapped in a `<div>`, in one browser build with pinned fonts. Two spellings that drew identically there can still differ in:

- **Line breaking:** where a line may break, as the wrapping table shows, and how a hyphen appears at the break.
- **Search and comparison:** a search for the plain spelling misses the variant, and the two compare unequal.
- **Accessibility output:** a screen reader can read a mark, a selector or another script's letter differently, or spell it out.
- **Linguistic interpretation:** a Persian non-joiner marks a morpheme boundary that tools rely on; a no-break space before French punctuation follows typographic rules.
- **Model behaviour:** a language model reads the code points, not the pixels, so it sees every variant as different text and can be steered by the difference.

Another font, size, browser or operating system can make an identical pair visible or a visible pair identical. A font that implements a variation sequence the tested fonts ignore draws it differently. A font or browser upgrade calls for a new measurement, not a change of policy.

## Reproduce

The rendering results are measured outside the ordinary tests, with pinned inputs; the admission list above is checked by them. These commands need a checkout of the repository, which holds the tools; the packaged documentation does not. From its root, with Node.js, Chromium and a release build of `text-inspect`:

```sh
uv run --no-project python -I text-policy/tools/corpus/fetch.py
uv run --no-project python -I text-policy/tools/lookalike/fetch.py
uv run --no-project python -I text-policy/tools/residual/prepare.py
cargo build --locked --release -p text-policy --bin text-inspect
nice -n 19 uv run --offline --no-project python -I text-policy/tools/residual/calibrate.py
nice -n 19 uv run --offline --no-project python -I text-policy/tools/residual/measure.py \
    --flores-archive target/corpus/sha256/b8b0b76783024b85797e5cc75064eb83fc5288b41e9654dabc7be6ae944011f6
uv run --offline --no-project python -I text-policy/tools/residual/report.py
```

`prepare.py` fetches the 24 pinned fonts listed in [fonts.toml](../tools/residual/fonts.toml); the lookalike fetch supplies the UTS #39 data the probes use. The browser build and `text-inspect` version of the published results are in [pins.json](evidence/residual/pins.json). [measure.py](../tools/residual/measure.py) · [render.mjs](../tools/residual/render.mjs) · [inkshift.mjs](../tools/residual/inkshift.mjs) · [report.py](../tools/residual/report.py)
