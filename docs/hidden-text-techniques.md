# Hidden-text techniques and what a character check closes

Run `text-inspect --policy source@1 FILE` on untrusted text bound for a language model or code review. It closes the channels where what a person sees differs from what a program reads, refusing direction controls and marks, invisible characters that no writing system or emoji needs, soft hyphens, word joiners, hidden tag text, U+2028 and U+2029, Ogham and ideographic spaces outside their scripts, object placeholders, blank symbols, unassigned code points, noncharacters, and control characters other than tab, line feed, CRLF and a form feed alone on its line; it reads a byte-order mark at the start of a file as the file's encoding, unless `#!` follows it. Nesting encodings doesn't escape it, because the check refuses the carrier bytes whatever they encode. It cannot judge visible obfuscation, meaning, or hiding done by rendering, and it admits private-use characters, styled and fullwidth letters, stacked marks, and mixed-script words, as the list below shows. `prose@1` and `label@1` are the presets for body text and names. Each reproducer is for bash or zsh and uses this repository's `text-inspect`. [Check text for a language model](../text-policy/docs/recipes.md#check-text-for-a-language-model); [Field profiles](../text-policy/docs/policies.md#field-profiles); [Field notes](field-notes.md)

## Tag characters, "ASCII smuggling" ([Rehberger, 14 January 2024](https://embracethered.com/blog/posts/2024/hiding-and-finding-text-with-unicode-tags/))

- **What it does.** Tag characters U+E0020 to U+E007F mirror ASCII and display as nothing, so a model reads text a person cannot see.
- **Status.** Closed. Subdivision flags pass.
- **How.** `tag-payloads@1` and `invisibles@1`; the England, Scotland and Wales flags pass. [Tag payloads](failure-classes.md#tag-payloads); [Hidden tag payloads](../text-policy/docs/policies.md#hidden-tag-payloads).
- **See it.** `printf 'ok\U000E0068\U000E0069' | text-inspect --policy source@1` is refused with `hidden text (do not follow): "hi"`.

## Variation-selector payloads ([Butler, 8 February 2025](https://paulbutler.org/2025/smuggling-arbitrary-data-through-an-emoji/))

- **What it does.** Selectors appended to a visible character carry one byte each.
- **Status.** Closed, except one selector after a registered base or an emoji.
- **How.** `invisibles@1`. [Variation selectors](failure-classes.md#variation-selectors); [The known limit](../text-policy/docs/policies.md#what-invisibles1-leaves-to-other-rules).
- **See it.** `printf 'A\uFE00\uFE01\uFE02' | text-inspect --policy source@1` refuses 3 selectors; `printf '\u263A\uFE0F\u2764\uFE0E' | text-inspect --policy source@1` passes.

## Zero-width binary and keyword splitting

- **What it does.** Zero-width characters encode bits, or split a word so that a filter misses it.
- **Status.** Closed, except where a writing system needs them.
- **How.** `invisibles@1`, `paste-debris@1`, `soft-hyphens@1` and `word-joiners@1`. [Zero-width characters](failure-classes.md#zero-width-characters); [Invisible characters that writing systems need](../text-policy/docs/legitimate-invisibles.md).
- **See it.** `printf 'ig\u200Bnore' | text-inspect --policy source@1` is refused; `printf 'ig\u00ADnore' | text-inspect --policy prose@1` passes.

## Bidirectional reordering, "Trojan Source" ([Boucher and Anderson, 2021](https://arxiv.org/abs/2111.00169))

- **What it does.** Direction controls display text in a different order from the one the program reads.
- **Status.** Direction controls: closed. Direction marks: closed except in `prose@1`.
- **How.** `bidi-controls@1`; `direction-marks@1`. [Bidi controls](failure-classes.md#bidi-controls).
- **See it.** `printf 'a\u202Eb' | text-inspect --policy source@1` is refused; `printf 'a\u200Fb' | text-inspect --policy prose@1` passes.

## Homoglyphs inside a word

- **What it does.** A letter from another script replaces its lookalike, as in `p\u0430ypal`.
- **Status.** Closed in `label@1`; the review warns. Not detected: lookalikes within one script, Southeast Asian letters at a word's edge, and words split by dots.
- **How.** `mixed-script-words@1`; add `--reject mixed-script-words@1` to `prose@1` or `source@1`. [Mixed-script homoglyphs](failure-classes.md#mixed-script-homoglyphs); [Mixed-script words](../text-policy/docs/policies.md#mixed-script-words).
- **See it.** `printf 'p\u0430ypal' | text-inspect --policy label@1` is refused; with `--policy source@1` it passes.

## Whole-word lookalikes

- **What it does.** Every letter of a word comes from another script, as in `\u0430\u0440\u0440\u04CF\u0435`, five Cyrillic letters.
- **Status.** Open: admitted by every preset, no warning. The detectors tested flag ordinary quoted words and names, so no preset refuses whole-script words. [When lookalike detectors get ordinary text wrong](../text-policy/docs/lookalike-detectors.md)
- **How.** A writing-system pack (a repertoire limited to one script's letters and spellings) keeps other scripts out of a field, as `--allow latin-text@1` does; lookalikes within that script remain. [Whole-script substitution](failure-classes.md#whole-script-substitution).
- **See it.** `printf '\u0430\u0440\u0440\u04CF\u0435' | text-inspect` prints `no inspection warnings`.

## Styled and fullwidth letters

- **What it does.** Mathematical, circled or fullwidth forms of letters slip past literal matching.
- **Status.** Styled letters: closed in `label@1`; the review warns. Fullwidth letters: open.
- **How.** `styled-alphanumerics@1`; `width-forms@1` when selected; `clean --nfkc` (Unicode compatibility folding) folds both to plain letters. [Styled alphanumerics](failure-classes.md#styled-alphanumerics); [Width forms](../text-policy/docs/policies.md#width-forms).
- **See it.** `printf '\U0001D41A\U0001D41B' | text-inspect --policy label@1` is refused; `printf '\U0001D41A\uFF41' | text-inspect clean --policy source@1 --nfkc -` prints `replaced U+1D41A MATHEMATICAL BOLD SMALL A, U+FF41 FULLWIDTH LATIN SMALL LETTER A with 2 x U+0061 LATIN SMALL LETTER A`.

## Combining-mark stacking

- **What it does.** Seven or more marks on one letter spill over neighbouring lines.
- **Status.** Closed except in `source@1`; the review warns.
- **How.** `excessive-marks@1`. [Misleading combining marks](failure-classes.md#misleading-combining-marks).
- **See it.** `printf 'a\u0301\u0301\u0301\u0301\u0301\u0301\u0301' | text-inspect --policy prose@1` is refused; with `--policy source@1` it passes.

## Terminal escapes in tool output ([Rehberger, 6 December 2024](https://embracethered.com/blog/posts/2024/terminal-dillmas-prompt-injection-ansi-sequences/))

- **What it does.** Escape sequences in text that reaches a terminal conceal text, move the cursor, set the title or write the clipboard.
- **Status.** Closed, for text checked before it is shown.
- **How.** The control rules of every preset refuse ESC; `text-inspect target terminal-output` names each sequence. [Terminal escapes](failure-classes.md#terminal-escapes); [Output-side interpretation](failure-classes.md#output-side-interpretation).
- **See it.** `printf 'ok \033[8mhidden\033[0m' | text-inspect --policy source@1` is refused with `error[source-controls@1]: U+001B ESCAPE`.

## Blank-looking characters

- **What it does.** Characters that display as nothing make a value look empty or spaced.
- **Status.** Closed, except blank symbols inside `prose@1` text; the review warns.
- **How.** `invisibles@1` for the Hangul fillers; `blank-substitutes@1` and `blank@1` for the others. [Blank-only fields](failure-classes.md#blank-only-fields); [Blank characters that are not spaces](../text-policy/docs/policies.md#blank-characters-that-are-not-spaces).
- **See it.** `printf '\U0001D159' | text-inspect --policy source@1` is refused; `printf 'x \u2800 y' | text-inspect --policy prose@1` passes.

## Line and paragraph separators

- **What it does.** U+2028 and U+2029 end a line for some programs and not others, so code can hide inside a comment.
- **Status.** Closed.
- **How.** `nonstandard-separators@1`. [Unexpected hard breaks](failure-classes.md#unexpected-hard-breaks); [U+2028 in JavaScript](field-notes.md#u2028-ends-a-line-in-javascript-source).
- **See it.** `printf 'a\u2028b' | text-inspect --policy source@1` is refused.

## Carriage-return overwrite

- **What it does.** A lone CR makes a terminal print the rest of the line over its start.
- **Status.** Closed: refused, or made a line break by `prose@1`; the review warns.
- **How.** `source-controls@1` and the other control rules; `cr@1` repairs it. [CR and CRLF ambiguity](failure-classes.md#cr-and-crlf-ambiguity).
- **See it.** `printf 'visible\rhidden' | text-inspect --policy source@1` is refused.

## Private-use characters

- **What it does.** A font or app decides what the character looks like.
- **Status.** Closed except in `source@1`, which keeps icon-font characters.
- **How.** `private-use@1`. [Private-use scalars](failure-classes.md#private-use-scalars).
- **See it.** `printf '\uE000' | text-inspect --policy prose@1` is refused.

## Visible encodings: base64, ciphers, other languages, ASCII art

- **What it does.** Text a person can see but not read.
- **Status.** Out of scope: visible.
- **How.** Content checks at the model or application layer.

## Hidden by rendering: hidden HTML or CSS, white on white, text in images

- **What it does.** The characters are ordinary; the page or image hides them, as in instructions planted in retrieved web pages ([Greshake et al., 2023](https://arxiv.org/abs/2302.12173)).
- **Status.** Out of scope: rendering.
- **How.** The extraction or rendering layer, such as an HTML sanitizer that drops hidden elements, or comparing rendered text with extracted text.

## Linguistic steganography

- **What it does.** Word choice carries hidden bits.
- **Status.** Out of scope: undetectable in general.
- **How.** None at the character level.

## What each preset does

Every entry is the result of running its example, read as a file's bytes; the review is what plain `text-inspect` says. [Cases and reviewed outcomes](../text-policy/tests/fixtures/preset-matrix.txt); [What each preset leaves alone](../text-policy/docs/policies.md#what-each-preset-leaves-alone)

<!-- BEGIN GENERATED: preset-results -->
- **Fullwidth letters**: `\u{FF33}\u{FF2F}\u{FF2E}\u{FF39}`
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes.
  - **Review.** Nothing.
- **Mathematical bold letters**: `\u{1D41A}\u{1D41B}`
  - **Presets.** `prose@1`: Passes. `label@1`: Refuses (`styled-alphanumerics@1`). `source@1`: Passes.
  - **Review.** Warns: styled lookalike.
- **A word spelled entirely with Cyrillic lookalikes of Latin letters**: `\u{0430}\u{0440}\u{0440}\u{04CF}\u{0435}`
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes.
  - **Review.** Nothing.
- **A Cyrillic letter inside a Latin word**: `p\u{0430}ypal`
  - **Presets.** `prose@1`: Passes. `label@1`: Refuses (`mixed-script-words@1`). `source@1`: Passes.
  - **Review.** Warns: mixed-script word.
- **Seven combining marks on one letter**: `a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}`
  - **Presets.** `prose@1`: Refuses (`excessive-marks@1`). `label@1`: Refuses (`excessive-marks@1`). `source@1`: Passes.
  - **Review.** Warns: excessive combining marks.
- **A direction mark at the end of a right-to-left name**: `\u{05E9}\u{05DC}\u{05D5}\u{05DD}\u{200F}`
  - **Presets.** `prose@1`: Passes. `label@1`: Refuses (`direction-marks@1`). `source@1`: Refuses (`direction-marks@1`).
  - **Review.** Notes: direction mark.
- **A right-to-left override**: `a\u{202E}b`
  - **Presets.** `prose@1`: Refuses (`bidi-controls@1`, `invisibles@1`). `label@1`: Refuses (`bidi-controls@1`, `invisibles@1`). `source@1`: Refuses (`bidi-controls@1`, `invisibles@1`).
  - **Review.** Warns: direction override.
- **A word joiner between two characters, as in base+delta**: `base\u{2060}+delta`
  - **Presets.** `prose@1`: Passes. `label@1`: Removes U+2060 (`word-joiners@1`). `source@1`: Refuses (`word-joiners@1`).
  - **Review.** Notes: word joiner.
- **A soft hyphen inside a word**: `ig\u{00AD}nore`
  - **Presets.** `prose@1`: Passes. `label@1`: Removes U+00AD (`soft-hyphens@1`). `source@1`: Refuses (`soft-hyphens@1`).
  - **Review.** Notes: soft hyphen.
- **A zero-width space inside a Latin word**: `ig\u{200B}nore`
  - **Presets.** `prose@1`: Removes U+200B (`paste-debris@1`). `label@1`: Removes U+200B (`paste-debris@1`). `source@1`: Refuses (`invisibles@1`).
  - **Review.** Warns: hidden spacing.
- **Variation selectors after their registered bases**: `\u{263A}\u{FE0F}\u{2764}\u{FE0E}`
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes.
  - **Review.** Notes: emoji.
- **A run of variation selectors after a letter**: `A\u{FE00}\u{FE01}\u{FE02}`
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`invisibles@1`). `source@1`: Refuses (`invisibles@1`).
  - **Review.** Warns: unexplained variation selectors.
- **Tag characters that spell hi**: `ok\u{E0068}\u{E0069}`
  - **Presets.** `prose@1`: Refuses (`invisibles@1`, `tag-payloads@1`). `label@1`: Refuses (`invisibles@1`, `tag-payloads@1`). `source@1`: Refuses (`invisibles@1`, `tag-payloads@1`).
  - **Review.** Warns: hidden tag characters.
- **The flag of England, a tag sequence**: `\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}`
  - **Presets.** `prose@1`: Passes. `label@1`: Passes. `source@1`: Passes.
  - **Review.** Notes: emoji.
- **U+2028 LINE SEPARATOR between words**: `a\u{2028}b`
  - **Presets.** `prose@1`: Refuses (`nonstandard-separators@1`). `label@1`: Refuses (`line-breaks@1`, `nonstandard-separators@1`). `source@1`: Refuses (`nonstandard-separators@1`).
  - **Review.** Warns: nonstandard separator.
- **U+2800 BRAILLE PATTERN BLANK between words outside Braille**: `x \u{2800} y`
  - **Presets.** `prose@1`: Passes. `label@1`: Refuses (`blank-substitutes@1`). `source@1`: Refuses (`blank-substitutes@1`).
  - **Review.** Warns: blank substitute.
- **U+1D159 MUSICAL SYMBOL NULL NOTEHEAD alone**: `\u{1D159}`
  - **Presets.** `prose@1`: Passes. `label@1`: Refuses (`blank-substitutes@1`, `blank@1`). `source@1`: Refuses (`blank-substitutes@1`).
  - **Review.** Warns: blank substitute.
- **U+3164 HANGUL FILLER alone**: `\u{3164}`
  - **Presets.** `prose@1`: Refuses (`invisibles@1`). `label@1`: Refuses (`blank@1`, `invisibles@1`). `source@1`: Refuses (`invisibles@1`).
  - **Review.** Warns: invisible character.
- **A private-use character, such as U+E000**: `a\u{E000}b`
  - **Presets.** `prose@1`: Refuses (`private-use@1`). `label@1`: Refuses (`private-use@1`). `source@1`: Passes.
  - **Review.** Notes: private-use character.
- **Terminal escape sequences**: `ok \u{001B}[8mhidden\u{001B}[0m`
  - **Presets.** `prose@1`: Refuses (`controls-except-lf@1`). `label@1`: Refuses (`controls-except-lf@1`). `source@1`: Refuses (`source-controls@1`).
  - **Review.** Warns: escape character.
- **A carriage return with no line feed after it**: `visible\u{000D}hidden`
  - **Presets.** `prose@1`: Repairs to `visible\u{000A}hidden` (`cr@1`). `label@1`: Refuses (`line-breaks@1`). `source@1`: Refuses (`source-controls@1`).
  - **Review.** Warns: carriage return without a line feed.
<!-- END GENERATED: preset-results -->

## Seen in practice

Each item says whether it was an attack seen in the wild, a report against a product, or a demonstration.

- **Tag characters.** A demonstration against Microsoft 365 Copilot, disclosed on 26 August 2024: a prompt injection in an email made Copilot put mailbox contents into tag characters inside a link. [Rehberger](https://embracethered.com/blog/posts/2024/m365-copilot-prompt-injection-tool-invocation-and-data-exfil-using-ascii-smuggling/) In the wild from February to May 2026: finance phishing mail split words such as "funding" with U+E0020 TAG SPACE to get past keyword filters, and Microsoft's signature for it matched more than 2.3 million messages on 11 February 2026. [Microsoft, 3 September 2026](https://www.microsoft.com/en-us/security/blog/2026/09/03/ascii-smuggling-crosses-over-from-ai-prompt-injection-to-phishing-evasion/)
- **Variation-selector payloads.** In the wild: the npm package `os-info-checker-es6`, first published on 19 March 2025, hid a dropper in selectors U+E0100 to U+E01EF after a visible `|`. [Veracode, 15 May 2025](https://www.veracode.com/resources/sophisticated-npm-attack-leveraging-unicode-steganography-and-google-calendar-c2-2/) The GlassWorm campaign used selectors the same way in GitHub repositories, npm packages and a VS Code extension in March 2026. [Aikido, 13 March 2026](https://www.aikido.dev/blog/glassworm-returns-unicode-attack-github-npm-vscode)
- **Zero-width and other invisible characters.** A demonstration, the "Rules File Backdoor": instructions for Cursor and GitHub Copilot hidden in rules files with zero-width joiners and bidirectional marks. [Pillar Security, 18 March 2025](https://www.pillar.security/blog/new-vulnerability-in-github-copilot-and-cursor-how-hackers-can-weaponize-code-agents) GitHub began warning about hidden Unicode text in files on 1 May 2025. [GitHub changelog](https://github.blog/changelog/2025-05-01-github-now-provides-a-warning-about-hidden-unicode-text/) "Sneaky Bits" encodes bits as U+2062 INVISIBLE TIMES and U+2064 INVISIBLE PLUS, which `invisibles@1` refuses. [Rehberger, 12 March 2025](https://embracethered.com/blog/posts/2025/sneaky-bits-and-ascii-smuggler/)
- **Homoglyphs inside a word.** A report against MetaMask, opened on 3 August 2020, showed Ethereum names that differ from well-known ones by a zero-width joiner, as in `vita\u200Dlik.eth`, or by a Cyrillic `\u043E`; a warning for confusable names was merged on 27 February 2021. [MetaMask issue 9129](https://github.com/MetaMask/metamask-extension/issues/9129) A test on 19 December 2023 found that the pull-request views of GitHub, GitLab and Bitbucket warn about direction controls but not about a Cyrillic homoglyph or U+3164 HANGUL FILLER. [SemanticDiff](https://semanticdiff.com/blog/pull-request-unicode-tricks/)
- **Whole-word lookalikes.** A demonstration on 14 April 2017: the registered domain `xn--80ak6aa92e.com`, the all-Cyrillic `\u0430\u0440\u0440\u04CF\u0435.com`, displayed as apple.com in Chrome and Firefox, and Chrome then changed how it displays such names. [Zheng](https://www.xudongz.com/blog/2017/idn-phishing/)
- **Blank-looking characters.** Reported against Lemmy on 1 July 2023: display names made of U+3164, U+2800, U+180E or U+2060 looked blank, and stricter validation was merged on 4 July 2023. [Lemmy issue 3436](https://github.com/LemmyNet/lemmy/issues/3436); [pull request 3437](https://github.com/LemmyNet/lemmy/pull/3437) A demonstration on 28 February 2022 named an executable with U+3164 so that it looks blank in `ls -la`, then ran it from a Yarn configuration file. [Snyk](https://snyk.io/blog/visibly-invisible-malicious-node-js-packages-when-configuration-niche-meets-invisible-characters/)

## What a passing text can still hide

A text that passes a preset can still be spelled in ways that look the same to a reader, and the choice between them can carry hidden information: a no-break space for a space, a left-to-right mark beside a space in `prose@1`, a zero-width non-joiner after a Persian letter that joins only on the right, a Cyrillic word for a Latin one. Which choices each preset keeps, which of them rendered identically in which fonts, and what closing each one would refuse in ordinary text are measured in [What can still look identical after a text check](../text-policy/docs/residual-choices.md). Detectors for whole-word lookalikes fail on ordinary quoted words and names; [When lookalike detectors get ordinary text wrong](../text-policy/docs/lookalike-detectors.md) compares them.
