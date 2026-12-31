# Field notes: what text does in practice

These are facts about real text that would surprise a careful developer, in its characters, encodings, normalization, rendering and terminals, each with a one-line way to see it and what to do about it. Read the titles and open the entries that match what you build: a form, a linter, a CI check or a command-line tool. Where a fact is already a class in the [failure-class catalogue](failure-classes.md), the entry links there instead of repeating it, and [hidden-text techniques](hidden-text-techniques.md) lists the ways text is hidden from language models and reviewers, with what a character check closes.

The commands are for bash or zsh, whose `printf` understands `\uXXXX` and `\UXXXXXXXX`. `text-inspect` is this repository's inspector; build it with `cargo build --release --locked -p text-policy --bin text-inspect` and put `target/release` on your `PATH`. Characters are written as U+XXXX and their Unicode name, so this page itself holds only ASCII. Terms used below: a **scalar** is one Unicode code point other than a surrogate; a **grapheme** is what a reader sees as one character; **NFC** and **NFKC** are Unicode canonical and compatibility normalization forms; a **virama** is the Indic mark that suppresses a consonant's inherent vowel; and **FLORES-200** is a corpus of the same sentences professionally translated into each of about 200 languages: 997 in its dev split and 2,009 with devtest.

## Text from people

### Emoji carry U+FE0F where Unicode registers no variation sequence

U+FE0F VARIATION SELECTOR-16 asks for the emoji form of a character that also has a text form, and Unicode lists those characters in `emoji-variation-sequences.txt`. Real text puts it after emoji that have only one form: the README title of a large open-source project is U+1F99C PARROT, U+FE0F, U+1F517 LINK SYMBOL. Some input methods put it there: GTK 3's emoji chooser appends U+FE0F to every emoji it inserts (`add_emoji` in [gtkemojichooser.c](https://github.com/GNOME/gtk/blob/11ba24a1f643447d98c09cf71dfe5be305d94733/gtk/gtkemojichooser.c) on the `gtk-3-24` branch), and GTK 4's did until [the fix in 4.14.0](https://github.com/GNOME/gtk/commit/7b589f991d7656930deb85e144d4ee4e76c89759). A check that refuses every selector outside the registered list refuses that README.

- **See it:** `grep -c '^1F99C' emoji-variation-sequences.txt` prints `0` for the [Unicode 18.0 file](../bounded-unicode/tools/ucd-18.0.0/emoji-variation-sequences.txt), which does list U+2764 HEAVY BLACK HEART. `printf '# \U0001F99C\uFE0F Parrot\n' | text-inspect --policy source` prints `requirements met`, while a second selector, `printf '# \U0001F99C\uFE0F\uFE0F Parrot\n' | text-inspect --policy source`, is refused with `error[invisibles]: U+FE0F VARIATION SELECTOR-16`.
- **Do:** accept one U+FE0E or U+FE0F directly after any character with the `Emoji` property. An emoji then has three admitted spellings, with U+FE0E, with U+FE0F or with neither, a choice of the kind every checker already leaves open (see [hidden text](#hidden-text-needs-only-tag-characters-or-variation-selectors)). text-policy accepts one selector after an emoji and refuses a chain of two or more. [Invisibles and format characters](../text-policy/docs/policies.md#invisibles-and-format-characters)

### Persian and Bengali spell ordinary words with invisible joiners

U+200C ZERO WIDTH NON-JOINER is part of everyday Persian spelling: 713 of 997 Persian sentences in the FLORES-200 corpus contain one between two letters. Bengali writes RA with a ya-phala as U+09B0 U+200D U+09CD U+09AF: U+200D ZERO WIDTH JOINER before the virama keeps the RA from turning into a reph. A rule that removes every invisible character changes these words.

- **See it:** `printf '\u0645\u06CC\u200C\u062E\u0648\u0627\u0647\u0645\n' | text-inspect` and `printf '\u09B0\u200D\u09CD\u09AF\n' | text-inspect` both print `no inspection warnings`, while `printf 'a\u200Db\n' | text-inspect` prints `warning[joiner]: U+200D ZERO WIDTH JOINER`. [Corpus counts](../text-policy/docs/evidence/corpus/incidence.md#findings); [The Unicode Standard 18.0, section 12.2, "Interaction of Repha and Ya-phalaa"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/)
- **Do:** judge a joiner by its neighbours, as text-policy's `invisibles` does, citing the Unicode chapters for each context. [Unexplained joiners](failure-classes.md#unexplained-joiners); [Invisibles and format characters](../text-policy/docs/policies.md#invisibles-and-format-characters)

### Indic text puts invisible characters where no standard explains them

FLORES-200 Telugu writes a zero-width space between an English loanword that ends in a virama and the Telugu suffix after it, as in U+0C38 U+0C46 U+0C1F U+0C4D U+200B U+0C32 U+0C4B ("in the set"), in 33 of 2,009 Telugu sentences (dev and devtest): deleting the space as debris would join the loanword's last consonant and the suffix into one conjunct. Kannada, Malayalam and Oriya text, in Wikipedia, localization files and CLDR as well as FLORES-200, ends words with a virama and U+200C ZERO WIDTH NON-JOINER, as in U+0C86 U+0CAB U+0CCD U+200C ("off"), where the virama already shows and no source says what the non-joiner does. Neither is in The Unicode Standard, and keyboards differ: some type the non-joiner, others delete it when a space follows. The final non-joiner changes nothing on screen: every such word in FLORES-200 and in the localization data of the repository corpus shapes to the same glyphs with or without it, in at least two fonts per script.

- **See it:** `printf '\u0c38\u0c4d\u200b\u0c32\u0c4b\n' | text-inspect --policy prose` refuses `U+200B ZERO WIDTH SPACE between a virama and a letter`, and `printf '\u0c86\u0cab\u0ccd\u200c\n' | text-inspect --policy prose` removes the non-joiner. [Evidence for the observed spellings](../text-policy/docs/legitimate-invisibles.md#evidence-for-the-observed-spellings) · [Written sources](../text-policy/docs/evidence/indic/written-sources.md)
- **Do:** refuse a spelling whose effect you cannot show, such as the Telugu zero-width space, with its name rather than deleting the character, and ask a reader of the language: deleting that one joins two consonants. Remove a non-joiner after a word-final virama, as the keyboards do.

### Greek letters in technical text are not lookalikes, but Greek omicron is

A rule that flags any word mixing scripts flags `5\u03BCs`, with U+03BC GREEK SMALL LETTER MU, and `\u0394t`, with U+0394 GREEK CAPITAL LETTER DELTA, which are ordinary in technical writing. Those letters resemble no Latin letter. U+03BF GREEK SMALL LETTER OMICRON does, so `g\u03BFogle` is the spoof the rule exists for.

- **See it:** `printf '5\u03BCs, \u0394t\n' | text-inspect` prints `no inspection warnings`; `printf 'g\u03BFogle\n' | text-inspect` prints `warning[mixed-script-word]: U+03BF GREEK SMALL LETTER OMICRON (Greek) in a Latin word`.
- **Do:** treat Greek letters with no Latin lookalike as Latin inside a Latin word, as `mixed-script-words` does. Its list comes from UTS #39 confusable data. [Mixed-script words](../text-policy/docs/policies.md#mixed-script-words)

### A word wholly in lookalike letters passes a mixed-script check, and so does a dotted name

A mixed-script check looks for one word that mixes scripts. `\u0430\u0440\u0440\u04CF\u0435` is five Cyrillic letters (U+0430, U+0440 twice, U+04CF and U+0435) that read as "apple", so it mixes nothing. A dot ends a word, so `a.\u0430.b`, with U+0430 CYRILLIC SMALL LETTER A between dots, is three single-script words.

- **See it:** `printf '\u0430\u0440\u0440\u04CF\u0435.com\n' | text-inspect` and `printf 'a.\u0430.b\n' | text-inspect` both print `no inspection warnings`, while `printf 'a\u0430b\n' | text-inspect` warns.
- **Do:** for names that must not collide, compare UTS #39 confusable skeletons, or restrict the field to one writing system with a pack. text-policy catches neither case today. [Whole-script substitution](failure-classes.md#whole-script-substitution); [Account names and identifiers](../text-policy/docs/policies.md#account-names-and-identifiers)

### Ossetian and Chechen write Cyrillic words with Latin letters

Ossetian's Cyrillic alphabet has U+04D5 CYRILLIC SMALL LETTER A IE, but Ossetian names are often written with the identical U+00E6 LATIN SMALL LETTER AE: 6 of 60 sampled Ossetian person labels in Wikidata do. Chechen text often writes its palochka, U+04C0, as Latin capital I. To a mixed-script check each looks like a lookalike letter planted in a Cyrillic word.

- **See it:** `printf '\u041c\u0430\u043d\u0443\u044d\u043b\u00e6\n' | text-inspect --policy label` prints `error[mixed-script-words]: U+00E6 LATIN SMALL LETTER AE (Latin) in a Cyrillic word`, and `printf '\u0422I\u0430\u043b\u0445\u0438\u0433\n' | text-inspect --policy label` refuses the I. [Corpus counts](../text-policy/docs/evidence/corpus/fields.md#findings)
- **Do:** in a name field that serves these languages, fold U+00E6 and U+00C6 to U+04D5 and U+04D4, and I to U+04C0, inside Cyrillic words before checking or comparing, rather than refusing the name.

### Several characters display as nothing and make blank-looking names

U+3164 HANGUL FILLER and the other Hangul fillers have the `Default_Ignorable_Code_Point` property, so a renderer may show nothing. U+2800 BRAILLE PATTERN BLANK and U+1D159 MUSICAL SYMBOL NULL NOTEHEAD are ordinary symbols that draw nothing. Each is used for names that look empty, and a "not blank" check that only trims whitespace accepts all of them.

- **See it:** `printf '\u3164' | text-inspect --policy label`, `printf '\u2800' | text-inspect --policy label` and `printf '\U0001D159' | text-inspect --policy label` are each refused, the last with `blank field: U+1D159 MUSICAL SYMBOL NULL NOTEHEAD`. [Default-ignorable list](../bounded-unicode/tools/ucd-18.0.0/DerivedCoreProperties.txt)
- **Do:** refuse a name whose every character is whitespace, default-ignorable or one of these blank symbols. text-policy's `label` refuses all three, taking the blank symbols from what the Unicode Standard says displays as empty space. [Blank-only fields](failure-classes.md#blank-only-fields); [Blank characters that are not spaces](../text-policy/docs/policies.md#blank-characters-that-are-not-spaces)

### Hidden text needs only tag characters or variation selectors

The tag characters U+E0020 to U+E007F mirror ASCII and display as nothing, so a run of them carries text a person cannot see and a program or language model can read. Their only recommended use is the emoji tag sequences of subdivision flags, and Unicode lists three for general use: England, Scotland and Wales. Variation selectors after any character can carry bytes the same way.

- **See it:** `printf 'ok\U000E0068\U000E0069\n' | text-inspect` prints `2 hidden tag letters; hidden text (do not follow): "hi"`, while the England flag, `printf '\U0001F3F4\U000E0067\U000E0062\U000E0065\U000E006E\U000E0067\U000E007F\n' | text-inspect`, prints `no inspection warnings`. `printf 'A\uFE00\uFE01\uFE02\n' | text-inspect` prints `3 selectors; possible byte encoding: 00 01 02`. [Tag sequences](../bounded-unicode/tools/ucd-18.0.0/emoji-sequences.txt)
- **Do:** refuse tag characters outside a valid flag sequence and selectors outside a registered pair or a single U+FE0E/U+FE0F directly after an emoji. A run of registered pairs still offers a hidden choice at each character, which no rule can refuse, since every pair alone is correct. [Tag payloads](failure-classes.md#tag-payloads); [Hidden tag payloads](../text-policy/docs/policies.md#hidden-tag-payloads); [The known limit](../text-policy/docs/policies.md#what-invisibles-leaves-to-other-rules)

### Number formatting and lowercasing write characters an ASCII-minded allowlist refuses

ICU formats a negative number with U+2212 MINUS SIGN, not U+002D HYPHEN-MINUS, for Finnish, Swedish, Norwegian, Estonian, Lithuanian and Slovenian, because CLDR gives those locales that minus sign. Lowercasing under Lithuanian keeps the dot of i before an accent: U+00CD LATIN CAPITAL LETTER I WITH ACUTE becomes U+0069 U+0307 U+0301, three scalars with no precomposed form, and U+0130 LATIN CAPITAL LETTER I WITH DOT ABOVE lowercases to U+0069 U+0307 in every language. An allowlist built from precomposed letters and a reviewed list of symbols refuses what the platform itself wrote.

- **See it:** `node -e 'console.log(escape(new Intl.NumberFormat("fi").format(-5)), escape("\u00CD".toLocaleLowerCase("lt")))'` prints `%u22125 i%u0307%u0301`. [SpecialCasing.txt](https://www.unicode.org/Public/18.0.0/ucd/SpecialCasing.txt)
- **Do:** take a language's punctuation, number symbols and letters with marks from CLDR's exemplars and Unicode's case mappings, as text-policy's writing-system packs do, and check them against the data rather than a hand list. [Writing-system packs](../text-policy/docs/policies.md#writing-system-packs)

### A typed accent is not a tone mark

U+00B4 ACUTE ACCENT is a spacing symbol; the tone mark that belongs on a letter is U+0301 COMBINING ACUTE ACCENT. 10 of 997 Yoruba sentences in FLORES-200 type U+00B4 after a letter, as in U+1EB9 U+00B4, so a search for the correctly spelled word misses them. NFKC makes it worse: it turns U+00B4 into a space followed by U+0301, which then sits on the space.

- **See it:** `printf '\u1EB9\u00B4\n' | text-inspect` prints `no inspection warnings` and only notes `Typography: Compatibility character (1, first U+00B4 ACUTE ACCENT at 1:2)`. [U+00B4 in UnicodeData.txt](../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) maps it to `<compat> 0020 0301`.
- **Do:** in fields for languages written with tone marks, replace a letter followed by U+00B4 with the letter and U+0301, then apply NFC. text-policy notes the character, and its `apostrophe-variants` rule leaves an accent that ends a word: it repairs U+00B4 only between two letters, where Aymara, Kirundi and Guarani writers type it for an apostrophe (409 of 410, 170 of 172 and 8 of 11 of their accents in FLORES-200 dev and devtest) and Yoruba writers almost never (1 of 18).

### A wrong decoding leaves C1 control characters

When UTF-8 bytes are decoded as Windows-1252 and saved again, bytes 0x81, 0x8D, 0x8F, 0x90 and 0x9D become the C1 controls of the same number: Windows-1252 assigns them no character, and the decoder browsers use maps them to those controls. An example data file in a large open-source project reads `Grace ` followed by U+00F0, U+0178, U+008D and U+2019, which are the UTF-8 bytes F0 9F 8D 92 of U+1F352 CHERRIES decoded that way. A C1 control in UTF-8 text usually points at such a decoding error upstream.

- **See it:** `printf 'Grace \u00F0\u0178\u008D\u2019\n' | text-inspect` prints `warning[c1-control]: U+008D REVERSE LINE FEED`. [WHATWG windows-1252 index](https://encoding.spec.whatwg.org/index-windows-1252.txt)
- **Do:** fix the decoding where the text entered the system instead of deleting the control, which leaves the rest of the garbled text in place. [Malformed UTF-8](failure-classes.md#malformed-utf-8)

## Text in repositories

### LGPL 2.x licence texts contain form feeds

The GNU Library and Lesser GPL version 2.0 and 2.1 texts contain nine U+000C FORM FEED characters as page breaks, each alone on its line, in GNU's own copy and in copies vendored into projects; GNU-style C sources separate their pages the same way. A check that refuses every control character refuses these files.

- **See it:** `tr -cd '\f' < lgpl-2.1.txt | wc -c` prints `9` for [GNU's copy](https://www.gnu.org/licenses/old-licenses/lgpl-2.1.txt), and `grep -c $'^\f$' lgpl-2.1.txt` prints `9` too. `printf 'GNU LGPL\n\f\nsection 2\n' | text-inspect --policy source` passes; `printf 'GNU LGPL\fsection 2\n' | text-inspect --policy source` prints `error[source-controls]: U+000C FORM FEED (FF)`.
- **Do:** let a page break alone on its line pass and refuse a form feed anywhere else, as `source` does. [Control characters](../text-policy/docs/policies.md#control-characters)

### XML refuses C0 control characters, even written as `&#12;`

XML 1.0 allows TAB, LF and CR and no other C0 control character, whether written raw or as a character reference. So a U+000C FORM FEED, such as an LGPL page break, pasted into an SVG, a `.docx` or a feed makes the document ill-formed, and a conforming parser refuses the whole file.

- **See it:** `printf '<a>GNU\fLGPL</a>\n' | xmllint --noout -` prints `parser error : PCDATA invalid Char value 12`. [XML 1.0 Fifth Edition, production [2] Char](https://www.w3.org/TR/2008/REC-xml-20081126/#NT-Char)
- **Do:** remove or replace C0 controls other than TAB, LF and CR before you write XML; escaping them does not help. `controls-except-tab-lf` refuses them. [Control characters](../text-policy/docs/policies.md#control-characters)

### A byte-order mark in the middle of a file comes from concatenation

U+FEFF at the start of a file is a signature that some Windows tools write. In the middle of a file it is almost always a second file appended to the first: in a notices file, a bundled package's licence began with one. There it is an invisible character inside a line, and a check reports it as such.

- **See it:** `printf '\uFEFFhello\n' | text-inspect` notes `Layout: File signature`; `printf 'end\n\uFEFF# MIT License\n' | text-inspect` prints `2:1: warning[byte-order-mark-in-text]: U+FEFF ZERO WIDTH NO-BREAK SPACE`.
- **Do:** strip a leading U+FEFF from each part before you concatenate files. `text-inspect --policy source` reads a file's leading one as its signature and still refuses one inside the text.

### A byte-order mark before `#!` turns a script into a shell script

The kernel runs a script only if its first two bytes are `#!`. With U+FEFF in front, `execve` fails with "Exec format error", and bash then runs the file as a shell script: it reports the first line as a command it cannot find, runs the rest and exits with the status of the last command. A Python script saved with a signature and started from bash is read by bash.

- **See it:** `printf '\uFEFF#!/bin/sh\necho second line ran\n' > bom.sh && chmod +x bom.sh && bash -c ./bom.sh; echo $?` prints `./bom.sh: line 1: #!/bin/sh: No such file or directory`, with an invisible U+FEFF before `#!`, then `second line ran` and `0`. [execve(2)](https://man7.org/linux/man-pages/man2/execve.2.html); bash 5.3 manual, [Command Search and Execution](https://www.gnu.org/software/bash/manual/html_node/Command-Search-and-Execution.html)
- **Do:** save scripts without a signature. `text-inspect --policy source` reads a file's leading signature as its encoding, except directly before `#!`, where it refuses it.

### A leading byte-order mark breaks Python's JSON and CSV readers

A file opened with `encoding="utf-8"` keeps a leading U+FEFF as a character. `json.load` then refuses the file with `Unexpected UTF-8 BOM (decode using utf-8-sig)`, although `json.loads` on bytes accepts it. `csv.DictReader` puts it into the first column name, so `row["Name"]` raises `KeyError` while the header looks like `Name`. Python's codec documentation says Microsoft introduced this signature for Notepad.

- **See it:** `printf '\uFEFFName,Age\r\nAda,36\r\n' > b.csv && python3 -c 'import csv; print(list(next(csv.DictReader(open("b.csv", encoding="utf-8", newline="")))))'` prints `['\ufeffName', 'Age']`. [Python 3.14, Encodings and Unicode](https://docs.python.org/3.14/library/codecs.html#encodings-and-unicode)
- **Do:** open text files that may come from Windows tools with `encoding="utf-8-sig"`, which drops a leading signature and otherwise reads UTF-8.

### Test snapshots and captured logs hold terminal escape sequences

Snapshot tests of terminal programs store their output, and in two large projects those files hold `ESC ] 8` hyperlink sequences and colour codes; captured logs hold colour codes and carriage returns. `cat` on such a file sends the sequences to your terminal, which acts on them: it can set the window title, change colours or move the cursor.

- **See it:** `printf 'ok \033]0;owned\007 done\n' | text-inspect target terminal-output -` prints `warning[title]: Changes the terminal window's title when it reaches a terminal.` `printf 'ok \033]0;owned\007 done\n' | cat -v` shows the sequence as `^[]0;owned^G`.
- **Do:** view such files with `cat -v` or `less`, and give their paths a `skip` line in the repository's `.text-policy`. [Output-side interpretation](failure-classes.md#output-side-interpretation); [Accommodate what an existing repository holds](../text-policy/docs/recipes.md#accommodate-what-an-existing-repository-holds)

### One embedding reorders code as an isolate does

The Trojan Source paper's early return puts U+2067 RIGHT-TO-LEFT ISOLATE inside a docstring, and defenses that refuse overrides and isolates often let embeddings through as the older, harmless-looking kind. At the end of a line an embedding does the same: with U+202B RIGHT-TO-LEFT EMBEDDING in place of U+2067, `''' then \u{202B}''' ;return` displays as `''' then return; '''`, and `x = \u{202B}1 - 2\u{202C};` displays as `x = 2 - 1;`, because digits inside a right-to-left embedding take its direction.

- **See it:** reorder either line with a Unicode Bidirectional Algorithm implementation, such as the `unicode-bidi` 0.3.18 crate's `BidiInfo::reorder_line`; `printf 'x = \u202B1 - 2\u202C;\n' | text-inspect --policy source -` refuses it under `direction-embeddings`. [Trojan Source, section 4.1](https://arxiv.org/abs/2111.00169) · [UAX #9, explicit directional embeddings](https://www.unicode.org/reports/tr9/tr9-52.html#Explicit_Directional_Embeddings)
- **Do:** refuse embeddings in code as you refuse overrides and isolates; admit them only in old translation catalogues that already hold them.

### U+2028 ends a line in JavaScript source

JavaScript counts U+2028 LINE SEPARATOR and U+2029 PARAGRAPH SEPARATOR as line terminators, so one inside a `//` comment ends the comment, and the rest of that visual line runs as code. Editors and review tools that do not break the line there show it as part of the comment.

- **See it:** `printf 'let x = "safe"; // note\u2028x = "ran";\nconsole.log(x);\n' > ls.js && node ls.js` prints `ran`. [ECMA-262 2025, section 12.3, Line Terminators](https://tc39.es/ecma262/2025/#sec-line-terminators)
- **Do:** refuse U+2028 and U+2029 in source files, as `source` does with `nonstandard-separators`. [Unexpected hard breaks](failure-classes.md#unexpected-hard-breaks)

## Terminals and pastes

### A lone CR hides the start of a line

A carriage return not followed by LF moves a terminal's cursor to the start of the line, and what follows overwrites what was there. CRLF does not hide anything, because the LF moves to the next line first. So a file can show one thing with `cat` and hold another.

- **See it:** `printf 'visible text\rhidden\n'` shows `hiddene text` on a terminal. `printf 'visible text\rhidden\n' | text-inspect` prints `warning[lone-carriage-return]: U+000D CARRIAGE RETURN (CR)`, and `text-inspect --policy source` refuses it.
- **Do:** refuse a lone CR in source and in single-line fields, as `controls-except-tab-lf` does. [CR and CRLF ambiguity](failure-classes.md#cr-and-crlf-ambiguity); [Control characters](../text-policy/docs/policies.md#control-characters)

### A control character inside a line may stand for a printed character

Text copied from a PDF can carry U+0003 END OF TEXT where the page shows `]`, because the extractor used a font's drawing code as a character. Deleting the control loses the bracket, and deleting a TAB between spreadsheet cells joins two values into one.

- **See it:** `printf 'see [12\u0003 and more\n' | text-inspect --policy prose` suggests `--replace U+0003=SPACE` and says `for ], write --replace U+0003=U+005D`. [The incident](from-a-pdf-to-the-kernel.md)
- **Do:** replace an in-line control with a space or with the character it stood for, never with nothing. [Font codes mistaken for characters](failure-classes.md#font-codes-mistaken-for-characters); [Clean pasted text](../text-policy/docs/recipes.md#clean-pasted-text)

### A paste can contain its own bracketed-paste end marker

Bracketed paste lets a program tell a paste from typing by wrapping it in start and end markers. A paste that itself contains the end marker ends the bracket early, and the rest arrives as typed input.

- **See it:** `printf 'echo hi\033[201~date\n' | text-inspect target terminal-paste -` prints `warning[paste-end-marker]: Ends a bracketed paste early, so the shell treats the rest as typed input.`
- **Do:** check text before you paste it at a prompt, and paste multi-line text into an editor instead. [Framing injection](failure-classes.md#framing-injection)

### The shell and the multiplexer count character widths separately

A shell's line editor places its cursor by its own count of the columns each character takes, and a terminal multiplexer draws the screen by its own. They disagree on emoji sequences, flags, keycaps and Devanagari conjuncts, and then an edit lands where the shell thinks the cursor is while the screen shows it elsewhere: the command on screen differs from the one that runs. tmux has an option to override the width it gives a code point.

- **See it:** [edit-line results](../paste/evidence/2026-12-15-edit-line.md) for bash and zsh inside tmux, Zellij, GNU Screen and others; the `codepoint-widths` option in the [tmux 3.6a manual](https://github.com/tmux/tmux/blob/3.6a/tmux.1).
- **Do:** in terminal output, mark a position inline rather than with a caret on the next line, which needs both sides to agree on widths. [Fidelity and display](failure-classes.md#fidelity-and-display)

## Normalization and lengths

### NFC can make text longer

NFC is usually described as composing, but it also decomposes: U+0958 to U+095F, the precomposed Devanagari nukta letters, become a letter and U+093C DEVANAGARI SIGN NUKTA. 88 of 997 Hindi sentences in FLORES-200 grow under NFC. A length limit checked before normalization passes text that is too long after it.

- **See it:** `printf '\u0958' | text-inspect measure` prints `1 scalar`; `printf '\u0958' | text-inspect --policy prose --limit scalars=..1` prints `refused: 1 place (scalars: 2, maximum 1, 1 over)` and `the repairs made the text longer, from 1 scalar`, because the limit counts the NFC output.
- **Do:** check limits on the text you store, after normalization. [NFC output expansion](failure-classes.md#nfc-output-expansion); [Choose a count](../text-policy/docs/design.md#choose-a-count)

### NFKC changes ordinary Thai, Korean and Japanese text

NFKC folds compatibility characters, and some of them are everyday spelling. U+0E33 THAI CHARACTER SARA AM becomes two characters; 545 of 997 Thai sentences in FLORES-200 contain it. Korean U+314B HANGUL LETTER KHIEUKH, typed twice as laughter, becomes conjoining jamo; U+FF5E FULLWIDTH TILDE, the range mark in 16 of 997 Japanese sentences, becomes `~`; U+00B2 SUPERSCRIPT TWO becomes `2` and U+2122 TRADE MARK SIGN becomes `TM`.

- **See it:** `printf '\u0E19\u0E49\u0E33 \u314B\u314B 1\uFF5E3 m\u00B2\u2122\n' | text-inspect clean --policy prose --nfkc -` lists `replaced U+0E33 THAI CHARACTER SARA AM with U+0E4D THAI CHARACTER NIKHAHIT, U+0E32 THAI CHARACTER SARA AA`, `replaced 2 x U+314B HANGUL LETTER KHIEUKH with 2 x U+110F HANGUL CHOSEONG KHIEUKH`, `replaced U+FF5E FULLWIDTH TILDE with U+007E TILDE` and `replaced U+00B2 SUPERSCRIPT TWO, U+2122 TRADE MARK SIGN with "2TM"`.
- **Do:** store text in NFC, and keep NFKC for comparison keys and identifiers. text-policy applies only NFC; `--nfkc` is an explicit cleaning step. [Compatibility folding](failure-classes.md#compatibility-folding); [Compatibility tables](../text-policy/docs/cleaning.md#compatibility-tables)

### A textarea counts a line break once, and the form sends two characters

HTML `maxlength` counts UTF-16 code units, with each line break counted as one. When the form is submitted, every line break becomes CR LF. So a server that enforces the same limit refuses text the browser accepted, and an offset computed on the textarea's value points one unit early in the posted value for each line break before it.

- **See it:** HTML Standard, [the `maxlength` attribute](https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#limiting-user-input-length:-the-maxlength-attribute) and [converting an entry list to name-value pairs](https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#converting-an-entry-list-to-a-list-of-name-value-pairs); the [Infra definition of length](https://infra.spec.whatwg.org/#string-length) as code units.
- **Do:** replace CR LF with LF in posted values before checking length or mapping offsets. [Where ranges point](../text-policy-ffi/README.md#where-ranges-point); [Choose a count](../text-policy/docs/design.md#choose-a-count)

### MySQL's `utf8` stores nothing above U+FFFF

In MySQL, `utf8` is a deprecated alias for `utf8mb3`, which holds only characters of the Basic Multilingual Plane, at most three bytes each. Emoji and many CJK and historic characters lie above U+FFFF, so a column that looks like UTF-8 cannot store them.

- **See it:** [The utf8mb3 Character Set, MySQL 8.4 Reference Manual](https://dev.mysql.com/doc/refman/8.4/en/charset-unicode-utf8mb3.html).
- **Do:** use `utf8mb4`. [Choose a count](../text-policy/docs/design.md#choose-a-count) maps other databases and languages to their length units.

### Tools count columns in different units

`rg --column` and `git grep --column` count bytes. The Language Server Protocol counts UTF-16 code units unless client and server agree otherwise. text-inspect counts Unicode scalars. After two accented letters, the same position is column 6 in one tool and column 4 in another.

- **See it:** `printf '\u00E9\u00E9 \u200B\n' > col.txt && rg --column "$(printf '\u200B')" col.txt` prints `1:6:`, and `text-inspect col.txt` prints `col.txt:1:4:`. [LSP 3.17, position encodings](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/)
- **Do:** state the unit wherever you print or accept a column, and convert at the boundary. [Coordinates](../text-policy/docs/design.md#coordinates)

## Text from PDFs

### Legacy Sami PDF fonts extract as Greek and mathematical symbols

Older Finnish statutory translations into Northern Sami embed the 8-bit Type 1 font `DeatnuRoman` with no `ToUnicode` map and a custom `/Encoding` `/Differences` table that reuses MacRoman symbol glyph names for Sami letters. The page draws Northern Sami letters, but text extractors emit Greek and mathematical symbols instead: in the three-page PDF of Finnish [Act 1725/1995 (Finlex, Northern Sami)](https://www.finlex.fi/fi/lainsaadanto/saamenkieliset/1995/sme/1725) ([PDF](https://www.finlex.fi/api/media/statute-sami-translation/688867/mainPdf/main.pdf), produced 1998-12-18 with Acrobat Distiller 2.0 for Windows), byte 0xB9 (`/pi`) extracts 40 times as U+03C0 GREEK SMALL LETTER PI where the page shows U+0111 LATIN SMALL LETTER D WITH STROKE, byte 0xB8 (`/product`) 34 times as U+220F N-ARY PRODUCT for U+010D LATIN SMALL LETTER C WITH CARON, byte 0xBD (`/Omega`) 14 times as U+2126 OHM SIGN for U+017E LATIN SMALL LETTER Z WITH CARON, and byte 0xBA (`/integral`) 4 times as U+222B INTEGRAL for U+014B LATIN SMALL LETTER ENG, with 0 occurrences of any of those four Sami letters (byte 0xBB `/ordfeminine` also extracts 49 times as U+00AA FEMININE ORDINAL INDICATOR for U+0161 LATIN SMALL LETTER S WITH CARON). An open-repertoire check accepts this text after NFC-normalizing U+2126 to U+03A9 GREEK CAPITAL LETTER OMEGA, and a mixed-script review flags only U+2126 because U+03C0 has no Latin lookalike and U+220F and U+222B are math symbols rather than letters.

- **See it:** on [Finlex's PDF of Act 1725/1995](https://www.finlex.fi/api/media/statute-sami-translation/688867/mainPdf/main.pdf) saved as `main.pdf`, `python3 -c 'from pypdf import PdfReader; print("\n".join(p.extract_text() or "" for p in PdfReader("main.pdf").pages))' | text-inspect --policy prose --allow latin-text` prints `refused: 92 places` (starting at `U+03C0 GREEK SMALL LETTER PI` and `U+220F N-ARY PRODUCT`); `pymupdf` and `pdfminer.six` extract the same 92 substituted scalars. For four words from that PDF, `printf 'o\u03C0\u03C0a \u220Fuovvova\u220F\u220Fat ie\u2126as m\u00E1\u222Bgasat\n' | text-inspect` warns only `warning[mixed-script-word]: U+2126 OHM SIGN (Greek) in a Latin word`; `printf 'o\u03C0\u03C0a \u220Fuovvova\u220F\u220Fat ie\u2126as m\u00E1\u222Bgasat\n' | text-inspect --policy prose` prints `accepted with 1 repair`; `printf 'o\u03C0\u03C0a \u220Fuovvova\u220F\u220Fat ie\u2126as m\u00E1\u222Bgasat\n' | text-inspect --policy prose --allow latin-text` prints `refused: 7 places`, while the real Northern Sami words `printf 'o\u0111\u0111a \u010Duovvova\u010D\u010Dat ie\u017Eas m\u00E1\u014Bgasat\n' | text-inspect --policy prose --allow latin-text` print `requirements met`.
- **Do:** check extracted text for a known writing system against a repertoire pack such as `--allow latin-text` so broken font maps fail loudly rather than passing as mixed symbols, and fix the font's `ToUnicode` map or re-extract with a font-specific table at the PDF boundary instead of guessing replacements downstream. [Missing or partial PDF mappings](failure-classes.md#missing-or-partial-pdf-mappings); [Font codes mistaken for characters](failure-classes.md#font-codes-mistaken-for-characters)
