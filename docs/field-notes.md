# Field notes: what text does in practice

These are facts about real text that surprised us while building and field-testing text-policy, each with a way to see it for yourself and what to do about it. Read the titles and open the entries that match what you build: a form, a linter, a CI check or a command-line tool. Where a fact is already a class in the [failure-class catalogue](failure-classes.md), the entry links there instead of repeating it, and [hidden-text techniques](hidden-text-techniques.md) lists the ways text is hidden from language models and reviewers, with what a character check closes.

An entry belongs here if it is about how text behaves in practice, in its characters, encodings, normalization, rendering, input or what it does at a destination, and would surprise a careful developer. Facts about one tool's defaults, repository statistics, general git, CI or runtime gotchas and packaging belong elsewhere.

The commands are for bash or zsh, whose `printf` understands `\uXXXX` and `\UXXXXXXXX`. `text-inspect` is this repository's inspector; build it with `cargo build --release --locked -p text-policy --bin text-inspect` and put `target/release` on your `PATH`. Characters are written as U+XXXX and their Unicode name, so this page itself holds only ASCII.

## Text from people

### Emoji carry U+FE0F where Unicode registers no variation sequence

U+FE0F VARIATION SELECTOR-16 asks for the emoji form of a character that also has a text form, and Unicode lists those characters in `emoji-variation-sequences.txt`. Real text puts it after emoji that have only one form: the README title of a large open-source project is U+1F99C PARROT, U+FE0F, U+1F517 LINK SYMBOL. Some input methods put it there: GTK 3's emoji chooser appends U+FE0F to every emoji it inserts (`add_emoji` in [gtkemojichooser.c](https://github.com/GNOME/gtk/blob/11ba24a1f643447d98c09cf71dfe5be305d94733/gtk/gtkemojichooser.c) on the `gtk-3-24` branch), and GTK 4's did until [the fix in 4.14.0](https://github.com/GNOME/gtk/commit/7b589f991d7656930deb85e144d4ee4e76c89759). A check that refuses every selector outside the registered list refuses that README.

- **See it:** `grep -c '^1F99C' emoji-variation-sequences.txt` prints `0` for the [Unicode 18.0 file](../bounded-unicode/tools/ucd-18.0.0/emoji-variation-sequences.txt), which does list U+2764 HEAVY BLACK HEART. `printf '# \U0001F99C\uFE0F Parrot\n' | text-inspect --policy source@1` prints `requirements met`, while a second selector, `printf '# \U0001F99C\uFE0F\uFE0F Parrot\n' | text-inspect --policy source@1`, is refused with `error[invisibles@1]: U+FE0F VARIATION SELECTOR-16`.
- **Do:** accept one U+FE0E or U+FE0F directly after any character with the `Emoji` property. An emoji then has three admitted spellings, with U+FE0E, with U+FE0F or with neither, a choice of the kind every checker already leaves open (see [hidden text](#hidden-text-needs-only-tag-characters-or-variation-selectors)). text-policy accepts one selector after an emoji and refuses a chain of two or more. [Invisibles and format characters](../text-policy/docs/policies.md#invisibles-and-format-characters)

### Persian and Bengali spell ordinary words with invisible joiners

U+200C ZERO WIDTH NON-JOINER is part of everyday Persian spelling: 713 of 997 Persian sentences in the FLORES-200 corpus contain one between two letters. Bengali writes RA with a ya-phala as U+09B0 U+200D U+09CD U+09AF: U+200D ZERO WIDTH JOINER before the virama keeps the RA from turning into a reph. A rule that removes every invisible character changes these words.

- **See it:** `printf '\u0645\u06CC\u200C\u062E\u0648\u0627\u0647\u0645\n' | text-inspect` and `printf '\u09B0\u200D\u09CD\u09AF\n' | text-inspect` both print `no inspection warnings`, while `printf 'a\u200Db\n' | text-inspect` prints `warning[joiner]: U+200D ZERO WIDTH JOINER`. [Corpus counts](../text-policy/docs/evidence/corpus/incidence.md#findings); [The Unicode Standard 18.0, section 12.2, "Interaction of Repha and Ya-phalaa"](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-12/)
- **Do:** judge a joiner by its neighbours, as text-policy's `invisibles@1` does, citing the Unicode chapters for each context. [Contextual invisibles](failure-classes.md#contextual-invisibles); [Invisibles and format characters](../text-policy/docs/policies.md#invisibles-and-format-characters)

### Greek letters in technical text are not lookalikes, but Greek omicron is

A rule that flags any word mixing scripts flags `5\u03BCs`, with U+03BC GREEK SMALL LETTER MU, and `\u0394t`, with U+0394 GREEK CAPITAL LETTER DELTA, which are ordinary in technical writing. Those letters resemble no Latin letter. U+03BF GREEK SMALL LETTER OMICRON does, so `g\u03BFogle` is the spoof the rule exists for.

- **See it:** `printf '5\u03BCs, \u0394t\n' | text-inspect` prints `no inspection warnings`; `printf 'g\u03BFogle\n' | text-inspect` prints `warning[mixed-script-word]: U+03BF GREEK SMALL LETTER OMICRON (Greek) in a Latin word`.
- **Do:** treat Greek letters with no Latin lookalike as Latin inside a Latin word, as `mixed-script-words@1` does. Its list comes from UTS #39 confusable data. [Mixed-script words](../text-policy/docs/policies.md#mixed-script-words)

### A word wholly in lookalike letters passes a mixed-script check, and so does a dotted name

A mixed-script check looks for one word that mixes scripts. `\u0430\u0440\u0440\u04CF\u0435` is five Cyrillic letters (U+0430, U+0440 twice, U+04CF and U+0435) that read as "apple", so it mixes nothing. A dot ends a word, so `a.\u0430.b`, with U+0430 CYRILLIC SMALL LETTER A between dots, is three single-script words.

- **See it:** `printf '\u0430\u0440\u0440\u04CF\u0435.com\n' | text-inspect` and `printf 'a.\u0430.b\n' | text-inspect` both print `no inspection warnings`, while `printf 'a\u0430b\n' | text-inspect` warns.
- **Do:** for names that must not collide, compare UTS #39 confusable skeletons, or restrict the field to one writing system with a pack. text-policy catches neither case today. [Visual deception](failure-classes.md#visual-deception); [Account names and identifiers](../text-policy/docs/policies.md#account-names-and-identifiers)

### Several characters display as nothing and make blank-looking names

U+3164 HANGUL FILLER and the other Hangul fillers have the `Default_Ignorable_Code_Point` property, so a renderer may show nothing. U+2800 BRAILLE PATTERN BLANK and U+1D159 MUSICAL SYMBOL NULL NOTEHEAD are ordinary symbols that draw nothing. Each is used for names that look empty, and a "not blank" check that only trims whitespace accepts all of them.

- **See it:** `printf '\u3164' | text-inspect --policy label@1`, `printf '\u2800' | text-inspect --policy label@1` and `printf '\U0001D159' | text-inspect --policy label@1` are each refused, the last with `blank field: U+1D159 MUSICAL SYMBOL NULL NOTEHEAD`. [Default-ignorable list](../bounded-unicode/tools/ucd-18.0.0/DerivedCoreProperties.txt)
- **Do:** refuse a name whose every character is whitespace, default-ignorable or one of these blank symbols. text-policy's `label@1` refuses all three, taking the blank symbols from what the Unicode Standard says displays as empty space. [Blank-only fields](failure-classes.md#hidden-whitespace); [Blank characters that are not spaces](../text-policy/docs/policies.md#blank-characters-that-are-not-spaces)

### Hidden text needs only tag characters or variation selectors

The tag characters U+E0020 to U+E007F mirror ASCII and display as nothing, so a run of them carries text a person cannot see and a program or language model can read. Their only recommended use is the emoji tag sequences of subdivision flags, and Unicode lists three for general use: England, Scotland and Wales. Variation selectors after any character can carry bytes the same way.

- **See it:** `printf 'ok\U000E0068\U000E0069\n' | text-inspect` prints `2 hidden tag letters; hidden text (do not follow): "hi"`, while the England flag, `printf '\U0001F3F4\U000E0067\U000E0062\U000E0065\U000E006E\U000E0067\U000E007F\n' | text-inspect`, prints `no inspection warnings`. `printf 'A\uFE00\uFE01\uFE02\n' | text-inspect` prints `3 selectors; possible byte encoding: 00 01 02`. [Tag sequences](../bounded-unicode/tools/ucd-18.0.0/emoji-sequences.txt)
- **Do:** refuse tag characters outside a valid flag sequence and selectors outside a registered pair. A run of registered pairs still offers a hidden choice at each character, which no rule can refuse, since every pair alone is correct. [Contextual invisibles](failure-classes.md#contextual-invisibles); [Hidden tag payloads](../text-policy/docs/policies.md#hidden-tag-payloads); [The known limit](../text-policy/docs/policies.md#what-invisibles1-leaves-to-other-rules)

### A typed accent is not a tone mark

U+00B4 ACUTE ACCENT is a spacing symbol; the tone mark that belongs on a letter is U+0301 COMBINING ACUTE ACCENT. 10 of 997 Yoruba sentences in FLORES-200 type U+00B4 after a letter, as in U+1EB9 U+00B4, so a search for the correctly spelled word misses them. NFKC makes it worse: it turns U+00B4 into a space followed by U+0301, which then sits on the space.

- **See it:** `printf '\u1EB9\u00B4\n' | text-inspect` prints `no inspection warnings` and only notes `Typography: Compatibility character (1, first U+00B4 ACUTE ACCENT at 1:2)`. [U+00B4 in UnicodeData.txt](../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt) maps it to `<compat> 0020 0301`.
- **Do:** in fields for languages written with tone marks, replace a letter followed by U+00B4 with the letter and U+0301, then apply NFC. text-policy notes the character but has no rule that repairs it.

### A wrong decoding leaves C1 control characters

When UTF-8 bytes are decoded as Windows-1252 and saved again, bytes 0x81, 0x8D, 0x8F, 0x90 and 0x9D become the C1 controls of the same number: Windows-1252 assigns them no character, and the decoder browsers use maps them to those controls. An example data file in a large open-source project reads `Grace ` followed by U+00F0, U+0178, U+008D and U+2019, which are the UTF-8 bytes F0 9F 8D 92 of U+1F352 CHERRIES decoded that way. A C1 control in UTF-8 text usually points at such a decoding error upstream.

- **See it:** `printf 'Grace \u00F0\u0178\u008D\u2019\n' | text-inspect` prints `warning[control]: U+008D REVERSE LINE FEED`. [WHATWG windows-1252 index](https://encoding.spec.whatwg.org/index-windows-1252.txt)
- **Do:** fix the decoding where the text entered the system instead of deleting the control, which leaves the rest of the garbled text in place. [Encoding](failure-classes.md#encoding)

## Text in repositories

### LGPL 2.x licence texts contain form feeds

The GNU Library and Lesser GPL version 2.0 and 2.1 texts contain nine U+000C FORM FEED characters as page breaks, in GNU's own copy and in copies vendored into projects. A check that refuses control characters refuses the licence file.

- **See it:** `tr -cd '\f' < lgpl-2.1.txt | wc -c` prints `9` for [GNU's copy](https://www.gnu.org/licenses/old-licenses/lgpl-2.1.txt). `printf 'GNU LGPL\fsection 2\n' | text-inspect --policy source@1` prints `error[controls-except-tab-lf@1]: U+000C FORM FEED (FF)`.
- **Do:** leave licence files out of the check with a pathspec, as in `git ls-files -z -- . ':(exclude,glob)**/LICENSE*' ':(exclude,glob)**/COPYING*'`. [Leave out files that hold such characters on purpose](../text-policy/docs/recipes.md#leave-out-files-that-hold-such-characters-on-purpose)

### XML refuses C0 control characters, even written as `&#12;`

XML 1.0 allows TAB, LF and CR and no other C0 control character, whether written raw or as a character reference. So a U+000C FORM FEED, such as an LGPL page break, pasted into an SVG, a `.docx` or a feed makes the document ill-formed, and a conforming parser refuses the whole file.

- **See it:** `printf '<a>GNU\fLGPL</a>\n' | xmllint --noout -` prints `parser error : PCDATA invalid Char value 12`. [XML 1.0 Fifth Edition, production [2] Char](https://www.w3.org/TR/2008/REC-xml-20081126/#NT-Char)
- **Do:** remove or replace C0 controls other than TAB, LF and CR before you write XML; escaping them does not help. `controls-except-tab-lf@1` refuses them. [Control characters](../text-policy/docs/policies.md#control-characters)

### A whole-file check blames the next person who edits the file

A zero-width space pasted into a changelog stays there, invisible, until someone looks for it. A CI check that inspects every changed file then fails each later commit that touches that file, for a character its author never typed. Replaying 300 commits of one large CLI project as pull-request checks, 6 of 299 commits would have failed this way: 3 for U+200B ZERO WIDTH SPACE in the changelog, 2 for a byte-order mark inside a bundled-licence file and 1 for a test file. None of the 6 findings was on a line the commit changed.

- **See it:** `printf -- '- \u200B\u200B**Experimental:** todos\n' | text-inspect` prints `warning[zero-width-space]: U+200B ZERO WIDTH SPACE (2 locations)`.
- **Do:** fail a pull request only for findings on lines it adds, and report the rest as a count so they can be fixed in their own commit. `text-inspect --policy source@1 --changed-lines change.diff`, given the output of `git diff -U0 BASE...HEAD`, does that: after a commit that only adds a plain line to such a changelog, it prints `nothing refused on the changed lines; 2 places refused on other lines` and exits 0. [Check a pull request](../text-policy/docs/recipes.md#check-a-pull-request)

### A byte-order mark in the middle of a file comes from concatenation

U+FEFF at the start of a file is a signature that some Windows tools write. In the middle of a file it is almost always a second file appended to the first: in a notices file, a bundled package's licence began with one. There it is an invisible character inside a line, and a check reports it as such.

- **See it:** `printf '\uFEFFhello\n' | text-inspect` notes `Layout: File signature`; `printf 'end\n\uFEFF# MIT License\n' | text-inspect` prints `2:1: warning[joiner]: U+FEFF ZERO WIDTH NO-BREAK SPACE`.
- **Do:** strip a leading U+FEFF from each part before you concatenate files. text-inspect reads a leading one as a signature with `--bom strip-encoded-signature` and still reports one inside the text.

### A byte-order mark before `#!` turns a script into a shell script

The kernel runs a script only if its first two bytes are `#!`. With U+FEFF in front, `execve` fails with "Exec format error", and bash then runs the file as a shell script: it reports the first line as a command it cannot find, runs the rest and exits with the status of the last command. A Python script saved with a signature and started from bash is read by bash.

- **See it:** `printf '\uFEFF#!/bin/sh\necho second line ran\n' > bom.sh && chmod +x bom.sh && bash -c ./bom.sh; echo $?` prints `./bom.sh: line 1: #!/bin/sh: No such file or directory`, with an invisible U+FEFF before `#!`, then `second line ran` and `0`. [execve(2)](https://man7.org/linux/man-pages/man2/execve.2.html); bash 5.3 manual, [Command Search and Execution](https://www.gnu.org/software/bash/manual/html_node/Command-Search-and-Execution.html)
- **Do:** save scripts without a signature. `text-inspect --policy source@1` refuses a leading U+FEFF unless you pass `--bom strip-encoded-signature`, so leave that option off for scripts.

### A leading byte-order mark breaks Python's JSON and CSV readers

A file opened with `encoding="utf-8"` keeps a leading U+FEFF as a character. `json.load` then refuses the file with `Unexpected UTF-8 BOM (decode using utf-8-sig)`, although `json.loads` on bytes accepts it. `csv.DictReader` puts it into the first column name, so `row["Name"]` raises `KeyError` while the header looks like `Name`. Python's codec documentation says Microsoft introduced this signature for Notepad.

- **See it:** `printf '\uFEFFName,Age\r\nAda,36\r\n' > b.csv && python3 -c 'import csv; print(list(next(csv.DictReader(open("b.csv", encoding="utf-8", newline="")))))'` prints `['\ufeffName', 'Age']`. [Python 3.14, Encodings and Unicode](https://docs.python.org/3.14/library/codecs.html#encodings-and-unicode)
- **Do:** open text files that may come from Windows tools with `encoding="utf-8-sig"`, which drops a leading signature and otherwise reads UTF-8.

### Test snapshots and captured logs hold terminal escape sequences

Snapshot tests of terminal programs store their output, and in two large projects those files hold `ESC ] 8` hyperlink sequences and colour codes; captured logs hold colour codes and carriage returns. `cat` on such a file sends the sequences to your terminal, which acts on them: it can set the window title, change colours or move the cursor.

- **See it:** `printf 'ok \033]0;owned\007 done\n' > t.log && text-inspect target terminal-output t.log` prints `warning[title]: Changes the terminal window's title when it reaches a terminal.` `cat -v t.log` shows the sequence as `^[]0;owned^G`.
- **Do:** view such files with `cat -v` or `less`, and exclude them from text checks by pathspec. [Output-side interpretation](failure-classes.md#fidelity-and-display); [Leave out files that hold such characters on purpose](../text-policy/docs/recipes.md#leave-out-files-that-hold-such-characters-on-purpose)

### U+2028 ends a line in JavaScript source

JavaScript counts U+2028 LINE SEPARATOR and U+2029 PARAGRAPH SEPARATOR as line terminators, so one inside a `//` comment ends the comment, and the rest of that visual line runs as code. Editors and review tools that do not break the line there show it as part of the comment.

- **See it:** `printf 'let x = "safe"; // note\u2028x = "ran";\nconsole.log(x);\n' > ls.js && node ls.js` prints `ran`. [ECMA-262 2025, section 12.3, Line Terminators](https://tc39.es/ecma262/2025/#sec-line-terminators)
- **Do:** refuse U+2028 and U+2029 in source files, as `source@1` does with `nonstandard-separators@1`. [Unexpected hard breaks](failure-classes.md#controls-and-layout)

### An issue body inside a workflow's `run:` is part of the script

In GitHub Actions, `${{ github.event.issue.body }}` inside `run:` is pasted into the shell script before it runs, so whoever writes the issue writes shell code. Workflow annotations have their own escaping too: a value in `file=` or `title=` must encode `%`, CR, LF, `:` and `,` as percent escapes.

- **See it:** GitHub's [security hardening guide](https://docs.github.com/en/actions/security-for-github-actions/security-guides/security-hardening-for-github-actions) recommends an intermediate environment variable; `escapeProperty` in the [actions toolkit's command.ts](https://github.com/actions/toolkit/blob/01538f29fbbf970ef8b044790b8c4f5139406db2/packages/core/src/command.ts) shows the five escapes.
- **Do:** pass untrusted text through `env:` and quote the variable in the script; escape annotation properties as the toolkit does.

## Terminals and pastes

### A lone CR hides the start of a line

A carriage return not followed by LF moves a terminal's cursor to the start of the line, and what follows overwrites what was there. CRLF does not hide anything, because the LF moves to the next line first. So a file can show one thing with `cat` and hold another.

- **See it:** `printf 'visible text\rhidden\n'` shows `hiddene text` on a terminal. `printf 'visible text\rhidden\n' | text-inspect` prints `warning[lone-carriage-return]: U+000D CARRIAGE RETURN (CR)`, and `text-inspect --policy source@1` refuses it.
- **Do:** refuse a lone CR in source and in single-line fields, as `controls-except-tab-lf@1` does. [CR and CRLF ambiguity](failure-classes.md#controls-and-layout); [Control characters](../text-policy/docs/policies.md#control-characters)

### A control character inside a line may stand for a printed character

Text copied from a PDF can carry U+0003 END OF TEXT where the page shows `]`, because the extractor used a font's drawing code as a character. Deleting the control loses the bracket, and deleting a TAB between spreadsheet cells joins two values into one.

- **See it:** `printf 'see [12\u0003 and more\n' | text-inspect --policy prose@1` suggests `--replace U+0003=SPACE` and says `for ], write --replace U+0003=U+005D`. [The incident](from-a-pdf-to-the-kernel.md)
- **Do:** replace an in-line control with a space or with the character it stood for, never with nothing. [Font codes mistaken for characters](failure-classes.md#extraction); [Clean pasted text](../text-policy/docs/recipes.md#clean-pasted-text)

### A paste can contain its own bracketed-paste end marker

Bracketed paste lets a program tell a paste from typing by wrapping it in start and end markers. A paste that itself contains the end marker ends the bracket early, and the rest arrives as typed input.

- **See it:** `printf 'echo hi\033[201~date\n' > p.txt && text-inspect target terminal-paste p.txt` prints `warning[paste-end-marker]: Ends a bracketed paste early, so the shell treats the rest as typed input.`
- **Do:** check text before you paste it at a prompt, and paste multi-line text into an editor instead. [Framing injection](failure-classes.md#paste-delivery)

### The shell and the multiplexer count character widths separately

A shell's line editor places its cursor by its own count of the columns each character takes, and a terminal multiplexer draws the screen by its own. They disagree on emoji sequences, flags, keycaps and Devanagari conjuncts, and then an edit lands where the shell thinks the cursor is while the screen shows it elsewhere: the command on screen differs from the one that runs. tmux has an option to override the width it gives a code point.

- **See it:** [edit-line results](../paste/evidence/2026-12-15-edit-line.md) for bash and zsh inside tmux, Zellij, GNU Screen and others; the `codepoint-widths` option in the [tmux 3.6a manual](https://github.com/tmux/tmux/blob/3.6a/tmux.1).
- **Do:** in terminal output, mark a position inline rather than with a caret on the next line, which needs both sides to agree on widths. [Fidelity and display](failure-classes.md#fidelity-and-display)

## Normalization and lengths

### NFC can make text longer

NFC is usually described as composing, but it also decomposes: U+0958 to U+095F, the precomposed Devanagari nukta letters, become a letter and U+093C DEVANAGARI SIGN NUKTA. 88 of 997 Hindi sentences in FLORES-200 grow under NFC. A length limit checked before normalization passes text that is too long after it.

- **See it:** `printf '\u0958' | text-inspect measure` prints `1 scalar`; `printf '\u0958' | text-inspect --policy prose@1 --limit scalars=..1` prints `refused: 1 place (scalars: 2, maximum 1)` and `the repairs made the text longer, from 1 scalar`, because the limit counts the NFC output.
- **Do:** check limits on the text you store, after normalization. [NFC output expansion](failure-classes.md#normalization); [Choose a count](../text-policy/docs/design.md#choose-a-count)

### NFKC changes ordinary Thai, Korean and Japanese text

NFKC folds compatibility characters, and some of them are everyday spelling. U+0E33 THAI CHARACTER SARA AM becomes two characters; 545 of 997 Thai sentences in FLORES-200 contain it. Korean U+314B HANGUL LETTER KHIEUKH, typed twice as laughter, becomes conjoining jamo; U+FF5E FULLWIDTH TILDE, the range mark in 16 of 997 Japanese sentences, becomes `~`; U+00B2 SUPERSCRIPT TWO becomes `2` and U+2122 TRADE MARK SIGN becomes `TM`.

- **See it:** `printf '\u0E19\u0E49\u0E33 \u314B\u314B 1\uFF5E3 m\u00B2\u2122\n' | text-inspect clean --policy prose@1 --nfkc -` lists `replaced U+0E33 THAI CHARACTER SARA AM with U+0E4D THAI CHARACTER NIKHAHIT, U+0E32 THAI CHARACTER SARA AA`, `replaced 2 x U+314B HANGUL LETTER KHIEUKH with 2 x U+110F HANGUL CHOSEONG KHIEUKH`, `replaced U+FF5E FULLWIDTH TILDE with U+007E TILDE` and `replaced U+00B2 SUPERSCRIPT TWO, U+2122 TRADE MARK SIGN with "2TM"`.
- **Do:** store text in NFC, and keep NFKC for comparison keys and identifiers. text-policy applies only NFC; `--nfkc` is an explicit cleaning step. [Compatibility folding](failure-classes.md#normalization); [Compatibility tables](../text-policy/docs/cleaning.md#compatibility-tables)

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
