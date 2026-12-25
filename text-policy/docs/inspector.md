# Check text files from the command line

Run `text-inspect FILE...` to learn what in each file deserves attention, and `text-inspect --policy PRESET FILE...` to check the files as a field with that policy would. Each finding is a line `PATH:LINE:COL: warning[ID]: U+XXXX NAME`, or `error[ID]` where a policy refuses, the exit status says whether every file passed, and `--format json`, `jsonl` or `github` gives the same results to a program or a CI system. For source code in CI, run `git ls-files -z | text-inspect --policy source@1 --skip-binary --files-from - --null --format github`, or for a pull request `--changed-lines`, which fails only on the lines it adds. To remove what a policy refuses, such as a control character pasted from a PDF, run the `clean` command its refusal suggests, such as `text-inspect clean --policy prose@1 --replace U+0003=SPACE FILE`, then add `-o PATH` to write the result. [Recipes](recipes.md) · [Cleaning](cleaning.md)

The release packages do not include the inspector: build it once from the root of a checkout, with Rust 1.95 or newer and a system linker, then run the binary it writes.

```sh
cargo build --release --locked -p text-policy --bin text-inspect
target/release/text-inspect copied.txt
```

The examples below write `text-inspect` for `target/release/text-inspect`.

## Terms

- **Scalar**: one Unicode code point other than a surrogate, the unit a column counts. **UTF-16 unit**: one 16-bit code unit, the unit JavaScript string lengths count; a scalar above U+FFFF takes two. **Grapheme** (grapheme cluster): what a reader sees as one character, such as `e` with a combining accent or a flag; one grapheme can hold several scalars.
- **Policy**: what a field accepts. It starts from a **preset**, such as `prose@1` for multiline text, `label@1` for names and labels or `source@1` for source code, which sets an action for each rule. A rule **rejects** what it matches, or **repairs** it, as `cr@1` turns CR line endings into LF.
- **Repertoire**: the characters a policy allows. It is unrestricted unless you allow writing-system **packs**, such as `latin-text@1`.
- **Edition**: the Unicode data a check used, such as `u18.0.0-e18.0-cldr49-r1`; JSON reports name it, and `--detail` adds it to a human report.
- **`tp1:` string** (pinned string): one exact policy with its edition and a checksum, for storing. A **short form**, such as `label@1:latin-text@1`, leaves out the edition and the checksum, for typing.
- **`@1`**: the version of an ID, as in `prose@1`. What an ID checks never changes; a change gets a new ID, such as `prose@2`.
- **Warning** and **note**: a warning deserves a look and makes `inspect` exit 1; a note only describes, as the **Typography** class (direction marks outside words, superscripts, compatibility characters such as ligatures, emoji, text not in NFC) and the **Layout** class (TAB, CRLF line endings, repeated, outer and line-end spaces) do.
- **NFC**: the composed form of a text, in which `e` and a combining accent are written as the one character `é`. `non-nfc@1` repairs a text into it.
- **Admission**: checking a text against a policy. It refuses at the first check that fails: decoding (ingress), a repair, the **candidate check** of the repaired text before NFC normalization, or the **output check** of the text it would accept.

## Read a report

Without a policy, each file gets a headline and one line per kind of warning, at its first location, in the order of the text:

```text
copied.txt: review recommended: 2 warning locations
copied.txt:2:1: warning[zero-width-space]: U+200B ZERO WIDTH SPACE (2 locations)
  Layout: Tab (1, first U+0009 CHARACTER TABULATION at 2:4)
```

A kind of warning that holds several characters names each of them, up to four, such as `warning[control]: U+0003 END OF TEXT, also U+000C FORM FEED (FF) (2 locations)`. A location is `PATH:LINE:COL`, a line and a column counted from 1, which editors and CI systems link to. LF ends a line, so CRLF is one line break and a lone CR is not; a column counts Unicode scalars, a TAB as one. A file that is not valid UTF-8 is located at its first malformed byte, by line and column and by byte offset, as in `invalid UTF-8 at byte 4`. Standard input is `<stdin>` in a text report and `-` in a JSON `path`, the name it was given as, unless `--stdin-filename NAME` names it in both.

Warnings are direction controls and other control characters, hidden content (tag characters, unexplained variation selectors, joiners, zero-width spaces), deceptive spelling (mixed-script words, styled lookalikes, U+2800 and U+FFFC, a direction mark between two letters or digits), other unusual text (detached or excessive combining marks, unassigned characters, nonstandard separators), and a lone CR, which overwrites its line on a terminal. Typography (direction marks elsewhere, superscripts such as m², compatibility characters such as the ligature U+FB01, emoji, Persian non-joiners, private use, non-NFC) and layout (TAB, CRLF line endings, repeated, outer and line-end spaces) are described on one line each, with the count of each kind and its first character and place, and never warn; a sequence not in NFC is named whole, with its NFC form, such as `U+0065 U+0308 at 3:3, NFC U+00EB LATIN SMALL LETTER E WITH DIAERESIS`; outer white space is white space before the text or after it beyond one final line ending, such as a blank line at the end. A mixed-script word names its odd letter, such as `U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word`, and hidden tag characters say what they spell, labelled `hidden text (do not follow)`, as does a run of variation selectors that can encode bytes, beside the bytes in hex. GitHub annotations and SARIF, which bots read, give only the length of either; JSON gives the decoded text in the `tags.text` and `possible_bytes.text` fields. A report is for people: give a model the accepted text, never a report. The counts are exact. A file with nothing unusual says `copied.txt: no inspection warnings` and its length, such as `UTF-8, 382 graphemes, 6 lines`; text read alone from standard input, as from the clipboard, adds that pasting it at a shell prompt runs each line when it has a line break. A leading U+FEFF is read as the file's signature, not as hidden spacing, except directly before the `#!` that starts a script, where it is a `bom-before-shebang` warning: the system cannot run such a script with the interpreter it names. Inspection never decides whether a field accepts a text; a policy does. [The review@1 classes](design.md#inspect-a-text-experimental)

`--detail` lists every location kept, up to `--findings`, in position order, each with an excerpt of its line, cut at 60 bytes on each side of the finding, with the finding marked inline as `[[...]]` and escaped whole, so no display width can move the mark off it. The characters of every other finding in the report are escaped in it too, so a Cyrillic letter that a mixed-script finding names never reads as Latin in the excerpt of a line break beside it. A warning adds what to do, in the catalogue's words the browser extension shows, and after a direction override how the rest of its line displays, both forms escaped; described locations are `note` lines, and a last line says how many locations it left out and why:

```text
invoice.txt:1:8: warning[direction-override]: U+202E RIGHT-TO-LEFT OVERRIDE
    invoice[[\u{202E}]]fdp.exe
    stored as "fdp.exe", displays as "exe.pdf"
    what to do: Remove it. The text then displays in the order it is stored.
```

What a report shows of the input, excerpts and file names included, is escaped by what it does to its reader. Characters that act or hide are always escaped, in every format: controls and ESC, direction controls, format and other invisible characters, tag characters, variation selectors, noncharacters, private-use and unassigned code points, spaces other than U+0020, malformed bytes as `\xFF`, and the finding's own characters, so no file can act on the terminal showing the report. Combining marks, emoji and letters of right-to-left scripts are escaped too, as `\u{05D0}`, in the text format, which a terminal shows: a terminal, a multiplexer and the program can disagree on their widths and order, and one disagreement corrupts the screen beyond the line. `--raw-unicode` shows them as they are, and GitHub annotations, read in a browser, always do. This default reverses when common terminals and multiplexers agree on grapheme widths. Every other letter, digit, punctuation mark and symbol prints as it is, so Latin, Greek, Cyrillic and CJK text reads normally. Characters of ambiguous width, such as curly quotes and dashes, print as they are too: the inline mark no longer depends on width, and escaping them would make Western excerpts unreadable, so only a terminal set to draw them wide can misalign the rest of such a line. A literal backslash is doubled. `--full-source` adds the whole input shown the same way. A file that starts with a UTF-16 byte-order mark adds the hint `looks like UTF-16LE (byte-order mark); check it with --encoding utf16le`, and one whose NUL bytes alternate with ASCII letters, as UTF-16 text without the mark is stored, adds `looks like UTF-16LE without a byte-order mark; check it with --encoding utf16le`, in place of a cleaning hint; other malformed input gets advice to find its real encoding and convert it. `--encoding utf8|utf16le|utf16be` decodes the input of inspect, measure, a policy check, `explain` and `anatomy`. [Counting units](design.md#choose-a-count)

## Check files against a policy

```sh
text-inspect --policy source@1 src/main.rs src/lib.rs
```

```text
src/main.rs: source@1: refused: 1 place (rule matches: bidi-controls@1 1; invisibles@1 1)
src/main.rs:2:17: error[bidi-controls@1, invisibles@1]: U+202E RIGHT-TO-LEFT OVERRIDE
  to preview a cleaning: text-inspect clean --policy source@1 --remove direction-controls src/main.rs
src/lib.rs: source@1: requirements met
checked 2 inputs: 1 refused, 1 passed
```

The headline names the policy by what it checks: a policy file given alone by its name, such as `md.policy`; the preset whose rules it has, with its packs, such as `prose@1 (latin-text@1)`; `label@1, modified (1 to 64 graphemes)` for a preset with length limits or with BOM handling other than the preset's, such as `source@1, modified (reads a byte-order mark as text)`, and `prose@1, modified (rejects emoji@1)` for a policy at most three rules away from a preset; `Selected checks (rejects bidi-controls@1)` or `Selected checks (5 rules, latin-text@1)` otherwise; `Writing systems only (latin-text@1)`; `Length only (1 to 40 graphemes)`; or `No field restrictions`. The debugger shows the same label. A refusal counts the places it lists, such as `refused: 5 places`, then what each rule matched, such as `(rule matches: bidi-controls@1 1; invisibles@1 1; line-breaks@1 3)`, since one character can break two rules; it names the check that failed when it is not the candidate check, where the rules are checked, such as `refused at ingress` for malformed input. Then comes one `error` line per place kept, in position order, naming every rule that matched there and the characters it found: a mixed-script word names its odd letter, as `U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word`, hidden tag text says what it spells, and a sequence not in NFC gives its NFC form. Characters outside the repertoire get one line per script, at the first of them, with the pack that would add them, such as `4 Cyrillic characters outside the selected repertoire, the first U+041F CYRILLIC CAPITAL LETTER PE; --allow cyrillic-text@1 adds Cyrillic, or accept any writing system`. A length limit gives the measured length and the bound, such as `graphemes: 31, maximum 20`, in the unit names every report uses (bytes, scalars, UTF-16 units, graphemes), adds `the repairs made the text longer, from 6 scalars` when the policy's repairs, such as NFC, grew a text that was within it, and each failing limit gets its own line. A refusal keeps its first 64 violations, whatever `--findings` asks for: its headline then counts at least the places it knows of, and its last line says how many rule matches were left out, such as `36 further rule matches not listed (a refusal keeps its first 64)`. A refusal at a check before the length limits says `length limits not checked`, since admission stops at the first check that fails. A repair that would join or split the letters around a character, such as a zero width space between `e` and a combining accent, is reported at that character, named, with why the policy refused instead of repairing. When a cleaning would remove or replace what the refusal names, such as a control character, a direction control, hidden tag text or a LINE SEPARATOR, the report ends with one next step, the `clean` command that previews it, such as `to preview a cleaning: text-inspect clean --policy prose@1 --remove U+000C draft.txt`; run it as it stands. The suggestion comes from the library, so the debugger's cleaning card proposes the same, and it checks each operation against every occurrence in the file, not only the 64 violations a refusal keeps. [Suggested cleaning](cleaning.md#suggested-cleaning) A direction mark gets no such command, since it controls reading order and removing it can change what readers see: the report says to check how the text reads without it, and names the repair to choose on purpose, such as `text-inspect --policy label@1 --repair direction-marks@1 name.txt`, or for a policy that repairs nothing, such as `source@1`, the check with the marks permitted for reviewed localization data. A control inside a line, touching a letter, may have stood for a character, as END OF TEXT stands for `]` in text from a PDF, so the command replaces it with a space everywhere instead of deleting it, and a line says so, where it first stands inside a line and how many other places, and how to write the character instead. The command fixes what the policy refuses and nothing more: a ligature such as U+FB02 is spelled out as letters only where the policy refuses it, and a line says so. A character the policy refuses in one place and accepts in another, such as a form feed beside text, which `source@1` refuses, and one alone on its line, a page break it accepts, gets no command, since a selector takes every occurrence: a line names the refused places to change by hand. A leading U+FEFF, which a file's encoding signature puts there, gets `--bom strip-encoded-signature` instead, as `what to do` advises; before the `#!` of a script it gets a line that says to save the file without it, since reading it as a signature would pass a script that cannot run. The command is tried before it is printed: when the policy would still refuse what no cleaning fixes, such as a word in another writing system, a line names it, such as `the cleaning cannot fix everything; the policy would still refuse repertoire@1 (4 places)`. It repeats the policy options as you gave them, such as `--policy md.policy`, and the options that read the input, such as `--encoding utf16le`, so it reads the input as the check did. For standard input it names the file `--stdin-filename` gave, which a pre-commit hook gives as the staged path, or else says to give it the same text on standard input. It quotes a file name that holds a control, format or non-ASCII character in ANSI-C quotes, as `$'x\u202Etxt'`, which bash and zsh read and which cannot act on the terminal. [Clean text](#clean-text) `--detail` adds each location's excerpt and a `what to do:` line, in the words of the shared catalogue every tool shows:

```text
x6.txt: prose@1: refused at the paste-debris@1 repair: 1 place | edition u18.0.0-e18.0-cldr49-r1
x6.txt:1:2: error[paste-debris@1]: U+200B ZERO WIDTH SPACE: Removing this character automatically would join or split the letters around it, which would change what was written.
    e[[\u{200B}]]\u{0301}
    what to do: Remove the character yourself and check the letters beside it.
```

## Check what a change adds

```sh
git diff -U0 origin/main...HEAD > change.diff
text-inspect --policy source@1 --skip-binary --changed-lines change.diff
```

`--changed-lines DIFF` takes its inputs from a unified diff, such as `git diff` writes, or `-` for standard input: each file the diff adds lines to, checked whole, so that rules which read the characters around a finding still see them. Only places on a line the diff adds are listed and fail the run. A place on another line is counted, not listed: the headline says `refused: 1 place on the changed lines; 2 on other lines`, a file refused only on other lines says `nothing refused on the changed lines; 2 places refused on other lines`, with outcome `pass-on-changed-lines` and exit 0, and one line before the summary counts what was left out and gives the command that shows it, such as `3 places in 2 files on lines the diff did not add were not reported; to see them, check the whole files: text-inspect --policy source@1 a.rs b.rs`, which `--format github` gives as a notice. An old file then fails a change that did not touch the offending line only in the incomplete case below. Run it where `git diff` names files from, the top of the repository. It applies to policy checks, without writing or `--require-unchanged`; any number of context lines works.

What counts as a changed line is git's: a place counts when any line it covers is one the diff adds, and a length limit, which is about the whole text, counts on every line, as does a `--final-newline` finding on an added last line. Line numbers count LF-ended lines in the diff and in the report alike, so a CRLF file needs nothing special. A rename without edits, a mode change or a deletion adds no line, so the file is not checked. Three kinds of file the diff changes are named as not checked, with outcome `skipped` and exit 0, so none is left out silently: a symbolic link, since its diff lines are the name it points to; a file the diff records as binary, which has no lines, such as an image or a file with a NUL byte; and a submodule (a gitlink, mode 160000), since its one changed line names a commit of another repository. A pull request that bumps a submodule is checked on its other files. Two cases are not exact. A refusal keeps its first 64 rule matches, so when it kept 64, none on a changed line, and a changed line comes after the last of them, the headline says the check is incomplete and the file fails, with the command that checks it whole, since a later match may be on that line; when some are on changed lines, it counts `at least` that many. Deleting lines can make a rule that reads the start or end of the text, such as a leading U+FEFF or outer white space, find something on a line the diff did not touch; that place is counted with the other lines, not failed.

`source@1` checks the literal bytes of source code: it refuses direction controls, hidden characters, tag text and terminal controls, and changes nothing. It cannot tell an identifier from a string or a comment. `--reject bidi-controls@1` alone refuses literal direction controls; ASCII escape spellings such as `\u202E` pass.

A pass says `requirements met` when the policy changed nothing, `valid UTF-8` for a policy with no field restrictions, and `accepted with N repairs (the output differs)` when it repaired the text, then one `change` line per place the text changed, in position order, naming the character removed or replaced and the rule that did it. The policy alone decides, but a pass never reads as clean while the default review warns: the headline adds `; the review warns about 1 place (run text-inspect FILE)`, as the debugger does. A repaired pass that wrote nothing ends with its next step, `the accepted text differs from the file: write it with -o PATH or --in-place`, since the file as it stands is not the accepted text. The headline gives the output's length only in a unit a limit bounds, such as `12 of 64 graphemes`; `--detail` gives all four counts and the edition. A list of more than 20 changes starts with a tally of their kinds, most frequent first, such as `300 changes [cr@1]: replaced U+000D CARRIAGE RETURN (CR), U+000A LINE FEED (LF) with U+000A LINE FEED (LF)`. Where repairs of several rules touch the same characters, as when `cr@1` turns a CR into LF and `outer-whitespace@1` then trims it, the line names both. A pass whose accepted text is empty, under a policy with no minimum length, ends with `the accepted text is empty; add --limit graphemes=1.. to require a value`. For CI checks that must not rewrite a file, add `--require-unchanged`: a text the policy would repair is then refused with outcome `changed` and exit 1.

```text
<stdin>: prose@1: accepted with 3 repairs (the output differs)
<stdin>:1:2: change[cr@1]: replaced U+000D CARRIAGE RETURN (CR), U+000A LINE FEED (LF) with U+000A LINE FEED (LF)
<stdin>:2:2: change[line-end-whitespace@1]: removed U+0020 SPACE
<stdin>:2:3: change[cr@1]: replaced U+000D CARRIAGE RETURN (CR), U+000A LINE FEED (LF) with U+000A LINE FEED (LF)
  the accepted text differs from the input: write it with -o PATH or --write
```

`explain` shows one admission with the original bytes in hex behind each violation and repair, each repair's ranges in the original input, in its pass and in the output, and takes `--range START..END` to mark and filter them. A range that starts or ends inside a scalar is marked so, in `explain` and in `anatomy`, which lists the scalars it overlaps whole.

## Build a policy

A policy is one base changed by modifiers, built in a fixed order whatever the order of the options: the edition, the base, the modifiers, then validation.

| Base | Policy |
| --- | --- |
| `--policy prose@1`, `label@1` or `source@1` | A preset: multiline prose, single-line names and labels, or source code, in any writing system |
| `--policy FILE` | The pinned `tp1:` string in a policy file; write `./prose@1` for a file named like a preset. A value that names no file and looks like a preset or a policy string, such as `prose` or `label@1:latin-text@1`, is refused with a hint |
| `--policy-string STRING` | A pinned `tp1:` string, or a short form such as `label@1:latin-text@1:graphemes=1..64` |
| none | Only what the modifiers select |

| Modifier | Change |
| --- | --- |
| `--allow PACK`, repeated | The repertoire is that union of writing-system packs, such as `latin-text@1` and `east-asian-text@1` |
| `--reject RULE`, `--repair RULE`, `--permit RULE` | One rule's action; `--permit` removes the rule |
| `--limit UNIT=BOUND` | Bounds of the accepted output: `UNIT=MAX`, `MIN..MAX`, `MIN..` or `..MAX` in `bytes`, `scalars`, `utf16` or `graphemes` |
| `--bom text` or `--bom strip-encoded-signature` | Whether a leading U+FEFF is text or a signature to remove; `source@1` strips it, except directly before `#!`, and the other presets keep it as text |
| `--edition ID` | The Unicode edition of a preset, a short form or modifiers alone; a pinned string names its own |

```sh
text-inspect --policy label@1 --permit mixed-script-words@1 name.txt
text-inspect --policy label@1 --limit graphemes=1..40 name.txt
text-inspect --policy prose@1 --reject paste-debris@1 draft.txt
```

Each subject takes one value: two different actions for one rule, two limits for one unit or two bases are errors, never resolved by order. A changed policy is labelled modified. `text-inspect --help` lists the rule, preset and pack IDs with their titles, and repairs run in a fixed order. [Field profiles and rules](policies.md)

## Write the accepted text

```sh
text-inspect --policy prose@1 -o clean.txt draft.txt
```

`-o PATH` writes the accepted text to a new file once the check has passed, and the report says `wrote N bytes to "clean.txt"`. It refuses an existing file unless `--overwrite` is given, which replaces the file and keeps its permissions, and never writes over the input under any name. `--in-place` replaces each input file, and takes several: for each, it writes the accepted text to a new file in the same directory with the same permissions, flushes it, checks that the input did not change meanwhile, and renames it over the input in one step. A file the policy refuses, or one that changed meanwhile, is left as it was and the others are still replaced. It refuses a symbolic link and a file with several hard links, leaves an unchanged file alone, and replaces a read-only file too, keeping it read-only, which the report says. Replacing a file needs its other names and identity, which this build sees only on Unix: elsewhere, as on Windows, `--in-place` and `-o --overwrite` onto an existing file refuse, saying so, rather than replace a file unchecked. `--write` puts the accepted bytes alone on standard output, and the headline and the change lines on standard error, unless `--quiet`. A refusal writes nothing. `--line-endings crlf` writes each line ending of the accepted text as CR LF, after the check, for a destination that wants them, such as a Windows tool; the report says `wrote N bytes to "clean.txt", the accepted text with each line ending written as CR LF`, and JSON adds `"line_endings":"crlf"` to `written`. The default, `lf`, writes the accepted text as it is, and there is no automatic mode. Accepted text is always UTF-8, so `-o` and `--in-place` refuse input read with `--encoding utf16le` or `utf16be`: convert the file first, or take the UTF-8 text from `--write`.

Never redirect the output onto the input, as in `text-inspect --policy prose@1 --write f > f`: the shell empties `f` before `text-inspect` starts, so the text is lost before the check begins. `text-inspect` refuses such a run with exit 2, for any operation, when standard output is a file it was asked to read. Use `--in-place`, or `-o` with another file.

## Clean text

```sh
text-inspect clean --policy prose@1 --remove U+000C --replace U+0003=U+005D draft.txt
text-inspect clean --policy prose@1 --replace U+2028=LF -o clean.txt draft.txt
```

`clean` runs the transforms you name, in the order you give them with `--collapse-spaces` last, then checks the whole result against the policy, which alone decides whether it is accepted. With no transform, it previews the policy's own repairs, which a plain policy check with `-o` writes the same way. Without `-o`, `--in-place` or `--write` it only previews: the headline says `accepted after cleaning` or `refused after cleaning`, each change gets a `PATH:LINE:COL: change[WHO]:` line in position order, naming the transform as you typed it, such as `--remove U+0003`, or the policy's repair that made it, and nothing is written. A change line names each character it removed or added, a run of one character once, as `removed 2 x U+0020 SPACE`. A removed control that stood inside a line, touching a character other than a space, ends its line with `may have stood for a character, in "...[1[[\u{0003}]] and..."; consider --replace`, quoting the text around it: END OF TEXT in PDF text often stood for a `]`, and a tab or BELL separated cells, so `--replace U+0009=SPACE` keeps the cells apart. A preview that changes something says `accepted after cleaning: 3 changes (the output differs)`, as a check says `accepted with 3 repairs`, and one that changes nothing says `requirements met; the cleaning changes nothing`. A text the policy still refuses gets its violations, located in the original file, and nothing is written; where another transform would fix what remains, the report ends with the `clean` command that adds it to yours, tried first, such as `--replace U+000D+U+000A=SPACE` for the CR of a CR LF line ending that the policy repairs into a line break. `--require-unchanged` makes a preview that would change the text fail with outcome `changed` and exit 1, for a CI check that files are already clean. Malformed input is refused at decoding, before any transform, as a policy check refuses it.

| Transform | Effect |
| --- | --- |
| `--remove SELECTOR` | Deletes what the selector matches |
| `--replace SELECTOR=WITH` | Writes `WITH`, which is `LF`, `SPACE` or `U+XXXX` scalars, in place of each match |
| `--collapse-spaces` | Turns each run of two or more spaces into one |
| `--fold-width` | Turns fullwidth and halfwidth forms into their usual forms, then normalizes to NFC; IDEOGRAPHIC SPACE stays |
| `--nfkc` | Applies NFKC: ligatures become letters, but superscripts also become digits and NO-BREAK SPACE a space |
| `--ascii-punctuation` | Turns curly quotes into `'` and `"`, en dashes into `-`, em dashes into `--` and the ellipsis into `...` |

A selector is `U+XXXX` scalars joined by `+`, or `controls`, `controls-except-line-endings`, `controls-except-tab-line-endings`, `direction-controls`, `direction-marks`, `invalid-tags` (hidden tag text) or `unexpected-invisibles` (what `invisibles@1` refuses, keeping joiners, emoji sequences, registered variation sequences and a U+FEFF inside the text, which `U+FEFF` removes). [Cleaning guide](cleaning.md)

## Check how a file ends

`--final-newline=one`, beside inspect or a policy, checks that each file ends with exactly one conventional line ending, LF or CRLF. `--final-newline=optional`, which `--final-newline` alone selects, allows a file without one, and `--final-newline=none` allows none. The mode goes after `=`: `--final-newline one` is refused with that hint, since `one` would read as a file. Three findings are distinct: a missing ending, extra endings (blank lines at the end), and an unusual one, such as a lone CR, VT, FF, NEL, U+2028 or U+2029. A finding is a `warning[final-newline]` line; in a file that otherwise passed, it makes the outcome `attention` and the exit status 1, and the headline says so first, as `notes.txt: prose@1: final-newline check failed; nothing else to fix`, so that no headline reads as a pass while the run fails. An empty file has no finding. Text policies treat a final line feed as text: `outer-whitespace@1` matches it, so a source scan checks file endings with this option instead.

```text
extra.txt:2:1: warning[final-newline]: 2 extra line endings at the end of the file (blank lines)
```

## Choose the inputs

Inputs are each `FILE` in order, then each path that `--files-from PATH` lists, one per line, or ended by NUL with `--null`. A line may end in LF or CRLF, and an empty entry, such as a blank line, is passed over. List entries are literal paths, so an entry `-` is a file of that name. `-` as a `FILE` is standard input, as is no `FILE` at all, and `--files-from -` reads the list from it; standard input can be read once. Put `--` before a `FILE` that starts with `-`. `text-inspect` has no recursive mode and no ignore file: choose the files with the tools that already do, such as `git ls-files` or `find -print0`. `--skip-binary` leaves unchecked each input that holds a NUL byte, is not UTF-8 or is not a regular file, such as a directory, a symbolic link to one or to nothing, which `git ls-files` lists, or a named pipe, which it does not read, so a list of every tracked file checks the text files alone: each gets a line such as `logo.png: not checked: not text (a NUL byte at byte 7)`, a warning in GitHub annotations and SARIF, outcome `skipped` and exit 0, and the summary counts them. A file that is not UTF-8 keeps the hint about its encoding that its refusal would give. It applies to batches read as UTF-8, without writing. Without it, a directory is an input that cannot be read, with a pointer to `git ls-files` and `find`, and a list entry that names no file says so, since `git diff --name-only` lists deleted files unless given `--diff-filter=d`.

Each input is checked on its own with its own caps. An input that cannot be read is reported, on standard error in a text report, and the others are still checked; an invalid option or policy stops the run before any input is read. A run over several inputs ends with a summary such as `checked 443 inputs: 2 refused, 1 not evaluated, 3 repaired, 437 passed`, each outcome in words that say what happened to the inputs, in this order: `refused`, `changed`, `flagged`, `malformed`, `different`, `unreadable`, `not evaluated`, `stopped`, `not checked`, `passed with places refused on other lines`, `repaired` (accepted with repairs, so the accepted text differs from the file), `passed` and `clear`. An empty list says `checked 0 inputs (the --files-from list is empty)`. `inspect`, `measure`, `target`, policy checks and `clean` previews take several inputs; `anatomy`, `explain`, writing and `compare` take their own.

`--quiet`, or `-q`, prints nothing but errors, for scripts that read the exit status alone.

## Choose an operation

`text-inspect help OPERATION`, or `--help` after the operation, shows that operation's options with examples, and for an operation that takes several inputs the options that choose them and their caps; `text-inspect --help` lists every option, rule, preset and pack. Options take a value as `--option VALUE` or `--option=VALUE`; `-h` is `--help`, `-V` is `--version`, `-q` is `--quiet` and `-o` is `--output`.

- **`FILE...` or `inspect FILE...`**: What deserves attention, by `review@1`: warnings, typography and layout, with exact counts
- **`--policy PRESET FILE...`**: Check against a preset, changed by any modifiers
- **`--print-policy-string POLICY`**: Print the pinned `tp1:` string to store, for any base and modifiers
- **`measure FILE...`**: Validity and the four counts
- **`explain POLICY FILE`**: One check with the bytes and provenance behind each violation and repair
- **`anatomy FILE`**: Every scalar with its bytes, UTF-16 units, properties and grapheme cluster, then each cluster of several scalars, or with `--detail` every cluster
- **`clean POLICY [TRANSFORM...] FILE...`**: Transform the text, then check it against the policy: a preview of each change, or the accepted text written with `-o`, `--in-place` or `--write`
- **`compare BEFORE AFTER`**: Byte equality, malformed UTF-8 included, the first differing offset, which input ended there when one is a prefix of the other, and each place they differ as a removal, an addition or a replacement with its line and column in both; past 512 edits, one region from the first difference to the last; `--detail` shows both around the first difference
- **`target terminal-output FILE...`**: What the text can do printed to a terminal, as a log is: escape sequences by family (CSI, window title, OSC 8 link, OSC 52 clipboard, unfinished), a CR without LF, backspace and other controls. LF, CRLF and TAB are ordinary. A file with nothing to flag gets a pointer to `text-inspect FILE` for hidden characters, which do not act on a terminal.
- **`target terminal-paste FILE...`**: What the text can do pasted at a prompt: each line break, a final one included, runs a command; Ctrl+C, Ctrl+D, erase keys, TAB, escape sequences and a bracketed-paste end marker change what runs
- **`facts FILE`**: Counts of every category, script, rule match and exemption, as JSON. Experimental.

## Editions

JSON reports name the Unicode edition whose data they used, and `--detail` adds it to a human report; character names, categories, scripts and grapheme counts all come from that edition. A policy file or `tp1:` string names its own edition. For everything else `--edition ID` selects one, and without it `text-inspect` uses the newest edition the build installs. An edition the build does not install is refused with exit status 4, never replaced by another, and the message lists the installed editions:

```text
text-inspect: edition "u18.0.0-e18.0-cldr49-r2" is not installed in this build (installed: u18.0.0-e18.0-cldr49-r1)
```

[Unavailable editions](../spec/edition-manifest-1.md#unavailable-editions)

## Policy strings

A `tp1:` string is one exact policy: its Unicode edition, repertoire, the action of every rule it uses, its length limits and byte-order-mark handling, ending in a checksum. It fits in one shell argument, a URL fragment, a config file or a ticket. Get one from `--print-policy-string` with any base and modifiers, or from the Policy string card of the text policy debugger, whose page link carries the same string; JSON reports give it as `policy.policy_string`. Store that string, not the short form, because the same short form names a different policy once a newer edition is installed. A build that cannot reproduce the policy refuses the string.

```sh
text-inspect --print-policy-string --policy prose@1 --allow latin-text@1 > prose-latin.policy
text-inspect --policy prose-latin.policy copied.txt
```

A policy file holds the string on a line of its own, which may end in LF, CRLF or nothing, with any blank lines and lines whose first character other than spaces and tabs is `#`. Anything else, such as white space around the string, a comment after it or a second policy line, is refused with the line number and the cause. The string itself is parsed as strictly as `--policy-string` parses a `tp1:` string, and the library's `Policy::parse` takes the string alone, without a line ending.

A short form leaves out `tp1:`, the edition and the checksum and can start from a preset, such as `prose@1:latin-text@1:emoji@1=reject`, or `any:invisibles@1=reject` for one rule alone. Its sections come in that order, preset, repertoire, then settings, each optional; packs are joined by `+` and settings by commas, each in any order and once, and `RULE=permit` removes one of the preset's rules. A string starting with `tp1:` must be exact. An invalid string exits 2 and names the defect and the bytes that show it, such as `its checksum "0000000000000000" (bytes 331..347) does not match the rest of the string`, and a string cut short says that it ends without its checksum. [Policy string specification](../spec/policy-string-1.md)

## Count what texts contain

`facts` counts what a text contains under one edition, independently of any policy, so a statistical tool or a corpus study can use the counts without running or parsing a policy. A match is a fact, not a refusal: `facts` exits 0 whenever counting completes, 1 for malformed UTF-8 and 3 when a text is longer than `--input-bytes` or needs more working storage than `--storage-bytes`. Its output is always JSON in an experimental format that every result and summary names in `format`.

```sh
text-inspect facts copied.txt
text-inspect facts --samples samples.jsonl --by language --results results.jsonl > summary.json
text-inspect facts --merge part-1.json part-2.json > summary.json
text-inspect facts --manifest
```

- **Features.** Each feature has an ID such as `prop/gc/Cf@1` (General_Category), `script/scx/Thai@1` (Script_Extensions membership), `rule/invisibles@1` (every completed match of that rule against the original text, without repairs), `repertoire/latin-text@1` (what that one pack refuses) or `exempt/invisibles@1/word-break-zwsp` (a zero-width space that `invisibles@1` passes between Thai words). `--manifest` lists them in order with their counting unit, under the inspection format `inspection-experimental-3`. Every result carries `feature_digest`, the SHA-256 of that manifest, so counts from different vocabularies cannot be mixed by mistake.
- **One text.** A result (`"format":"inspection-result-experimental-1"`) gives the lengths, the nonzero counts, up to `--spans` byte spans per feature (default 4) and two flags. `counts_complete` is false only when counting stopped. `detail_complete` is false when spans were left out, which never changes a count.
- **Samples.** `--samples` reads JSON Lines records with a string `id` and a string `text`, inspects each text on its own, and prints a summary (`"format":"inspection-summary-experimental-1"`) per value of the `--by` field. `--results PATH` also writes one result per sample to a new file; it refuses an existing file unless `--overwrite` is given, and refuses the samples file under any name and a symbolic link. The summary holds integer counts as decimal strings, the SHA-256 of each samples file, and up to `--witnesses` spans per feature (default 5). It keeps the spans with the lowest hash of sample, feature and span, so `--merge` of summaries over disjoint samples gives the same summary as one run. Merging the same samples file twice fails.
- **Bounds.** A samples run keeps every sample ID to refuse duplicates, and a summary keeps one entry per stratum. `--max-ids` (default 1,000,000), `--max-id-bytes` (default 67,108,864) and `--max-strata` (default 4,096, also checked when merging) bound them. Exceeding one exits 2 with a message naming the bound.
- **Scalar inventory.** `--inventory` inspects every Unicode scalar value alone, and `--ranges ID` lists one population. [Coverage audit](../coverage/u18.0.0-e18.0-cldr49-r1/audit.md)

## Outcomes and exit codes

Each conclusion has its own outcome, which JSON gives as `outcome` and the human headline as its verdict.

| Outcome | Exit | Meaning |
| --- | --- | --- |
| `clear` | 0 | `inspect` found nothing that warns |
| `pass` | 0 | An accepted text, valid input for `measure` or `anatomy`, identical bytes, or nothing for a terminal target to flag |
| `pass-on-changed-lines` | 0 | With `--changed-lines`, the policy refuses the text only on lines the diff does not add |
| `skipped` | 0 | Not checked: see `--skip-binary` and `--changed-lines` |
| `attention` | 1 | `inspect` found a warning, a terminal target found something that can act on a terminal or the program reading it, or `--final-newline` found something in a file that otherwise passed |
| `refuse` | 1 | The policy refuses the text, including malformed input it refuses at decoding |
| `changed` | 1 | With `--require-unchanged`, the policy accepts the text only with repairs, or a cleaning would change it |
| `invalid` | 1 | `inspect`, `measure`, `anatomy` or a terminal target read malformed input |
| `different` | 1 | `compare` found a differing byte |
| `not-evaluated` | 3 | An input is longer than `--input-bytes` |
| `stopped` | 3 | The check needs more working storage, output or report than its cap, or an allocation failed |
| `error` | 2 | A usage error, an invalid policy, an input that cannot be read, or an internal failure |
| `error` | 4 | An edition this build does not install |

No outcome that passes comes with a nonzero exit status, in any format. Several inputs exit with the first status present in the order 2, 4, 3, 1, 0, so one unreadable file fails the run even when another was refused, and each input keeps its own outcome. When the program reading standard output stops early, as `head` does, a report ends quietly with the exit status of its outcome, and `--write` exits 2 quietly, since the accepted bytes were not all delivered. A standard output that cannot be written, such as one opened read-only or one closed with `>&-`, is an error, exit 2, whenever there is something to write, and nothing says it was written. A closed standard output is told apart on Unix by what the system puts in its place, `/dev/null` opened for reading and writing, so `1<>/dev/null` counts as closed too; elsewhere it is not detected.

## Machine-readable output

The human report is for people and can change between releases. For programs, use `--format json` for one document, `--format jsonl` for one document per input on its own line, suited to long lists, `--format github` for GitHub workflow annotations, or `--format sarif` for one SARIF 2.1.0 log for code scanning. `--color always` colours the severities and verdicts of a text report, `never` leaves them plain, and `auto`, the default, colours them when standard output is a terminal and `NO_COLOR` is unset or empty; the colour codes come from a fixed table and never wrap the input's own bytes.

`--format sarif`, experimental, writes one log per run, whatever the number of inputs, from the same results as the GitHub annotations: a `run` of the `text-inspect` driver with `columnKind` `unicodeCodePoints`, since columns count scalars, one result per finding with its `ruleId` (the first rule; the message names the others), `level` (`error` for a refusal, `warning` for an inspection warning or an input not checked, `note` for a cut list), `message` and a location whose `uri` is the path with every byte outside the unreserved characters and `/` percent-encoded, and an `invocation` with the run's `exitCode`, `executionSuccessful` false for exit 2, 3 and 4, and the error message for a run that ended in one. An input that was not checked is a `warning` with `ruleId` `not-checked`, and the places `--changed-lines` left out on other lines are a `note` with no location, as in the other formats. It applies to inspect, measure, target, policy checks and `clean`. It validates against the SARIF 2.1.0 schema. Check the exit status, then parse standard output. `facts` writes JSON without `--format`.

Every JSON report starts with `schema` (`10`), `operation` (`inspect`, `measure`, `anatomy`, `explain`, `admit` for a policy check, `clean`, `compare` or `target`), `label` for a policy check or target (the policy's description, as the human headline gives it, or the target), `outcome` and `exit`, the input's own exit status. With several inputs, `--format json` writes one envelope, `{"schema":10,"results":[...],"inputs":N,"outcomes":{"pass":N,...},"exit":N}`, whose `results` holds each input's report in order; the envelope is used whenever `--files-from` is given or there are two or more `FILE`s, so a list of one still gets it. Under `--format json` or `jsonl`, every error is a JSON document too, and under `--format github` a `::error::text-inspect: MESSAGE` command on standard output: `{"schema":10,"outcome":"error","exit":2,"error":{"kind":"usage","message":"..."}}`, with kind `usage`, `policy`, `io` or `internal`, or `edition_unavailable` with exit 4, `requested_edition` and `installed_editions`. An input that cannot be read gets that document as its result, with its `operation` and `path`. A message about a file or stream gives the system's words without its error number, such as `cannot read "x.txt" (No such file or directory)`, since the number differs between systems; JSON gives it as `os_error`. An error message is cut at 2,048 bytes, so the document always fits a small allowance.

An input's name is `path`, a JSON string; a name that is not UTF-8 has U+FFFD in place of each malformed sequence, and `path_bytes_hex` gives its exact bytes in hex. A report with no result adds `error`, with its `kind` (`input_too_large`, `storage_capacity`, `output_capacity`, `report_capacity`, `allocation_failed` or `internal`), the `resource`, its `limit`, the `option` that raises it, a `message` and, for a file over the input cap, its `size`.

- A policy check and `explain` give `path`, `policy` (`edition`, `policy_string`, then `semantics`, the edition's digest and versions, `repertoire`, `rules`, `limits` and `bom`) and either a pass or a refusal. A pass gives `repair_count` and `accepted`: its `counts`, `ingress` (encoding, offset unit and any byte-order mark removed) and `repairs`. A refusal gives `ingress` and `refusal`: `at` (the check that failed), `counts` (the exact number of violations per rule, limit, repertoire or encoding) and `violations` (`items` in order, `total` and `truncated`), each with its `line` and `column` beside its `location`, except for a length limit, which locates the whole text. That record keeps every match, one per rule and span, as the proof of the refusal; to count places, as the text report does, read `places` instead: `items` in position order, each with its `line`, `column`, `location`, the `rules` that matched there, the `message` that names its characters, the `script` of its first character (such as `Devanagari`, or `null` for a length limit) and, with `--changed-lines`, whether it is on a `changed` line; `total`, the places among the matches the refusal kept; and `truncated`. A refused cleaning has no `places`, since its locations are in the proposed text. `--detail` adds a pass's `output`, the accepted text, and a refusal's `diagnostic`, the refused value at the failing check; `explain` always gives `output`, and adds `encoding`, `range` and `range_excerpt`. A pass also gives `changes`, the net changes in position order (`items`, `total`, `truncated`), each with its `original` and `output` byte ranges, the `removed` and `replacement` text, the `rules` and the `operations` (positions in the recipe) that made it, and its `precision`: `exact` for one repair or transform edit, `composed` for edits of several steps on the same characters, `coarse` for one region when the precise list did not fit the storage cap. `clean` adds `recipe`, the experimental recipe string, `changes` for a refusal too, from the original to the proposed text, and with `--detail` the transform `history` and the `proposed` text, which is never accepted output; a refused cleaning's violation locations are in the proposed text. `-o` and `--in-place` add `written`, with the `path` and `bytes` written, or `null`. `--changed-lines` adds `changed_lines`: `reported`, the places on changed lines, `other`, those on other lines, and `undecided`, true when the refusal kept 64 matches and a later one may be on a changed line; its envelope adds `changed_lines` with the `other` places and `other_inputs`. These are the admission records the C library writes, with lines and columns added. [C, Python and WebAssembly](../../text-policy-ffi/README.md)
- `inspect` gives `path` and `review`, the `review@1` record the debugger and the browser extension read too: `classification`, `edition`, `format` (`inspection-experimental-3`), `medium` (`file`), `outcome`, `warnings`, `classes` (locations per class), `reasons` (locations per reason, with its label), `rules` (raw matches per rule), `counts`, `ingress` and `locations` (the `items` the review kept, its best-ranked, in position order; `total`, `truncated`), each with its `class`, `reason`, `secondary` reasons, `rules`, `span`, `line`, `column`, `scalars` and, where they apply, `tags`, `possible_bytes` and `word`. `tags.text` and `possible_bytes.text` hold decoded hidden text, which whoever wrote the input chose: keep it from a model. Malformed input gives a `review` with `error` and `location`. The record is experimental: read it only after checking `format`. [The review record](design.md#inspect-a-text-experimental) `measure` gives `edition` and `counts`, or `failure` (`location`, `line`, `column` and `reason`) for malformed input.
- `--final-newline` adds `final_newline`: the `mode` and the `finding` (`missing`, `extra`, `unusual` or `null`), with its `line`, `column` and `span`.
- Locations are half-open byte ranges of the original input: `{"kind":"exact","span":[2,5]}`, `disjoint` with `spans`, `covering`, or `whole_field` for a length limit. A repair gives `rule`, `before` (UTF-8 bytes of the text its pass read), `replacement`, `source` (in the original input) with the `line` and `column` where it starts, and `surviving` (UTF-8 bytes of the accepted text, or `null` when no single range survives). [Coordinates](design.md#coordinates)
- `--full-source` adds `source`, the input bytes in the escaped notation of the human report. `compare` gives `first_difference`, `ended` (`before` or `after`) when that input is a prefix of the other, `differences` (`items`, each with its `kind`, `before` and `after` with `span`, `line` and `column`, and its `text` in words; `total`, `truncated`, `coarse`, and `unit`: `scalars`, or `bytes` when an input is not UTF-8), and with `--full-source` `before_source` and `after_source`. `anatomy` gives its scalars and clusters with the number left out. A terminal target gives `total`, `kinds` (each kind found and its count, most serious first) and `findings`, each with its `kind`, `source`, `line`, `column`, plain `message` and terminal `detail`, and for an escape sequence whether it is `complete` and an escaped `excerpt`. [Report fixtures](../tests/fixtures/inspector)

`--format github` writes one `::error file=PATH,line=L,col=C,title=ID::MESSAGE` command per place a policy refuses, and `::warning` for each review finding and each input not checked, so an annotation has the severity of its effect on the run; `--github-level warning` writes every one as a warning, and `--github-level error` every one as an error. It writes one `::error` command for each input with no result, then the summary, in Markdown for the job's summary page: the summary line, which names the policy and counts the annotations, so a reader can tell when a page shows only some of them, then one line per input that did not pass, such as ``- not checked: `logo.png` (git diff records it as binary, so it has no lines to check)``, its name in a code span. Files that pass print nothing. When a list is cut, by `--findings`, by a refusal's 64-violation ceiling or by the report cap, a last annotation says so, such as `936 further rule matches not listed (a refusal keeps its first 64)`, so a cut list never looks complete. A title that names several rules separates them with spaces, since GitHub would encode a comma. `compare` annotates each difference on the AFTER file; `anatomy` and `explain` show one input in detail and refuse the format. It percent-encodes the characters GitHub decodes, so a `file=` name with a CR, LF, `%`, `:` or `,` names the real file, and escapes the other characters that act or hide, so no file name or text can issue a command of its own. An escaped name is not the file's real name, so GitHub may not attach its annotations to the file, and a notice says so for each such file.

A report longer than `--report-bytes` leaves out optional detail first (texts, the decoded policy, edition versions), then list entries beyond a refusal's first violation, and adds `"cut":true`; a human report ends with `(report cut to the N-byte report cap)`. Everything else stays: the outcome, `operation`, `label`, paths, the policy string and edition, a refusal's `at`, `counts`, total and first violation, a pass's counts and `repair_count`, and an `inspect` record's counts. When that does not fit, the report is the error `report_capacity` alone, head and path, which always fits a small allowance past the cap, so a program always reads a document. In GitHub annotations the findings kept and the annotation saying how many were left out are what must fit. The cap counts the bytes of the report in its own format, but a report stops only when its mandatory part does not fit in some format, so that every format gives the same outcome and exit status: a cap that stops the JSON report stops the text report and the annotations too.

## Caps

Each cap applies to each input on its own, each option means one thing, and each is given at most once. The default input cap lets through every text file of a sample of about 30,000 files in 12 repositories, whose largest was 5.4 MB; a policy check of a 16 MiB file peaked at 21 to 85 MB of memory, the most for a text with 260,000 repairs.

- **`--input-bytes`**
  - **Default.** 8,388,608
  - **Scope.** Bytes of the input, each file of a comparison on its own. A longer input is not evaluated, and the headline names it, the cap and the option; the inspector reads at most one byte past the cap.
- **`--storage-bytes`**
  - **Default.** 72 per input byte plus 65,536: 604,045,312 for the default input cap
  - **Scope.** Working storage the engine holds at once in `inspect`, `measure`, a policy check and `explain`. A check that copies nothing, such as a pass with no repairs, needs none. `anatomy`, `compare` and the terminal targets use no engine storage, `--input-bytes` and `--findings` bound what they hold, and they refuse the flag.
- **`--output-bytes`**
  - **Default.** 4 per input byte
  - **Scope.** The accepted text that `--write`, `-o` or `--in-place` writes, and each text the engine makes on the way. A check that writes nothing is never stopped by its accepted copy, and the flag needs one of those three.
- **`--report-bytes`**
  - **Default.** 16 per input byte, at least 2,097,152: 134,217,728 for the default input cap
  - **Scope.** Bytes of each report. A longer report is cut as [Machine-readable output](#machine-readable-output) describes.
- **`--findings`**
  - **Default.** 100
  - **Scope.** Entries listed per list: inspection locations, a refusal's places (its violations in JSON), repairs, terminal findings, scalars and grapheme clusters. A refusal always lists its first violation and keeps at most its first 64. Counts and verdicts never depend on it.

When a cap stops a check, the report says which input, the resource, its amount and the option that raises it, such as `big.log: source@1: not evaluated: 9000000 bytes, longer than the 8388608-byte input cap; to check it, raise --input-bytes to at least 9000000`, and the input exits 3. The size comes from the file's metadata, since the inspector reads at most one byte past the cap; for standard input or a pipe it is unknown and left out. A check stopped by the storage cap says how far to raise it, the default for an input of that length, which is enough; one stopped by the output cap names the accepted text or a text the check made on the way to it, since the engine does not say which. An incomplete check never passes.
