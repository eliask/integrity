# Clean text before admission

When a policy refuses text that its author wants changed, such as END OF TEXT (U+0003) from a PDF, a LINE SEPARATOR (U+2028) from Word or a tab from a spreadsheet, check it against the policy and run the `clean` command the refusal suggests: `text-inspect --policy prose draft.txt` ends with that command, which previews each change, and `-o clean.txt` or `--in-place` writes the text once the policy accepts it, in the input's encoding form, as a policy check writes it ([Write the accepted text](inspector.md#write-the-accepted-text)). A control inside a line, such as that END OF TEXT, often stood for a character, so the suggestion writes a space there instead of deleting it and says how to write the character instead. Cleaning is experimental: its operations, recipe form, suggestion and change view may change in a later release. [Policies](policies.md) · [What each preset leaves alone](policies.md#what-each-preset-leaves-alone) · [Inspector guide](inspector.md#clean-text)

```sh
text-inspect --policy prose draft.txt
```

```text
draft.txt: prose: refused: 2 places
draft.txt:2:24: error[controls-except-lf]: U+0003 END OF TEXT
draft.txt:4:1: error[controls-except-lf]: U+000C FORM FEED (FF)
  to preview a cleaning: text-inspect clean --policy prose --remove U+000C --replace U+0003=SPACE draft.txt
  U+0003 END OF TEXT at 2:24 is inside a line, where it may have stood for a character, such as ] in text from a PDF: the command writes a space there; for ], write --replace U+0003=U+005D
```

Here the END OF TEXT stood for the `]` of `[1]`, so run the command with `--replace U+0003=U+005D` in place of `=SPACE`:

```text
$ text-inspect clean --policy prose --remove U+000C --replace U+0003=U+005D draft.txt
draft.txt: prose: accepted after cleaning: 2 changes (the output differs)
draft.txt:2:24: change[--replace U+0003=U+005D]: replaced U+0003 END OF TEXT with U+005D RIGHT SQUARE BRACKET
draft.txt:4:1: change[--remove U+000C]: removed U+000C FORM FEED (FF)
  preview only: nothing written; add -o PATH or --in-place to write the accepted text
```

Each line names who made the change: the transform you asked for, as you typed it, or the policy's own repair. A control removed from inside a line says it may have stood for a character. The transforms run in the order you give them, except `--collapse-spaces`, which runs last, and the policy's repairs run after them. A recipe with no operations previews the policy's own repairs. In Rust, `text_policy::transform::suggest_cleaning` gives the suggestion and `text_policy::transform::clean` runs a recipe and admits the whole transformed text: it gives accepted text only when the policy accepts it, and otherwise the refusal. The debugger's Clean a copy card starts from the same suggestion and cleans pasted text live, copying it as accepted only when the field accepts it; the C library and the Python and JavaScript bindings offer `clean`. [Suggested cleaning](#suggested-cleaning) · [C, Python and JavaScript](../../text-policy-ffi/README.md) · [Debugger](../../web/README.md#clean-a-copy)

```rust
use text_policy::transform::{Trial, clean, suggest_cleaning};
use text_policy::{Admission, Edition, Options, PolicyBuilder, PresetId};

fn paste(pasted: &str) -> Result<(), Box<dyn std::error::Error>> {
    let policy = PolicyBuilder::new(Edition::U18).preset(PresetId::PROSE).build()?;
    let options = Options::for_max_input(64 * 1024);
    let Admission::Refuse(refused) = policy.admit(pasted, &options)? else {
        return Ok(());
    };
    let suggestion = suggest_cleaning(&policy, pasted, &refused, None, &options)?;
    for found in suggestion.in_line() {
        // Show the author each control that may have stood for a character, and where.
        println!("U+{:04X} at byte {}", u32::from(found.scalar()), found.first().start);
    }
    if let (Some(recipe), Trial::Accepted) = (suggestion.recipe(), suggestion.trial()) {
        // A suggestion grants nothing: only the admission of the cleaned text gives accepted text.
        let cleaned = clean(recipe, &policy, pasted, &options)?;
        println!("{:?}", cleaned.accepted().map(|accepted| accepted.as_str()));
    }
    Ok(())
}
```

## Why cleaning is separate from admission

Admission has two actions on what a rule matches: refuse it, or make a repair that the policy declares equivalent for the field, such as CRLF to LF. Deleting a character or straightening a quote is a decision about the content, which the author or caller makes, so it is recorded as theirs. A transform never appears in admission's repair ledger, and admission checks the transformed text in full, because a deletion or a fold can join letters, form a new grapheme cluster or bring two spaces together. Refused text never becomes accepted output: a caller can show the proposed text, labelled as such, and the refusal.

The steps, in order:

1. Strict decoding. Malformed input is an error, never replaced with U+FFFD; decode it correctly first. `transform` keeps a leading U+FEFF as text; `clean` follows the policy's byte-order-mark setting.
2. The recipe's operations, in their declared order, except that `collapse-spaces` runs after all the others wherever the recipe lists it, so `nfkc` or a replacement cannot leave two spaces behind it. Each runs once over the text the previous one left, and none repeats until nothing changes. A recipe can have no operations: the proposed text is then the input.
3. The proposed text and its history: each operation's edits, in the coordinates of the text it was given.
4. Admission of the whole proposed text under the policy, with its own ledger.
5. The accepted text, or the refusal.

The call's `Options` bound every step: the input cap, the output cap for each text a step makes, and the storage cap for the texts and history held at once. A call that exceeds a cap gives an error, never partial text.

## Operations

- **`remove=SELECTOR`**
  - **What it does.** Deletes each match
  - **Watch for.** Deleting a character between two letters joins them. A control inside a line often stood for a character: U+0003 for a `]` in text copied from a PDF, BELL between table cells, a tab between columns. The change view marks each such removal (`may_stand_for_character`); consider `replace=U+0009>U+0020` or the character it stood for instead
- **`replace=SELECTOR>SCALARS`**
  - **What it does.** Writes the replacement in place of each match
  - **Watch for.** Adjacent matches each get one
- **`collapse-spaces`**
  - **What it does.** Replaces each run of spaces that holds two or more with one U+0020 SPACE. The spaces are U+0020, the no-break and width spaces that `space-variants` replaces and U+3000; the run also takes in the soft hyphens, zero-width spaces and other invisible characters that the policy's repairs would delete between them, so `a` SPACE ZERO WIDTH SPACE SPACE `b` becomes `a b` in one run, and running it again changes nothing
  - **Watch for.** Runs last; a single space beside an invisible character is left to the policy's repairs
- **`fold-width`**
  - **What it does.** Applies the Unicode `<wide>` and `<narrow>` mappings, and the `<vertical>` and `<small>` mappings of punctuation and symbols (U+FE10 to U+FE19, U+FE30 to U+FE48 and U+FE50 to U+FE6B, such as U+FE35 PRESENTATION FORM FOR VERTICAL LEFT PARENTHESIS to `(`), each to the one character its mapping names, so U+FE19 becomes U+2026 HORIZONTAL ELLIPSIS where NFKC goes on to three full stops, then NFC, except that IDEOGRAPHIC SPACE (U+3000) stays, as `width-forms` lets it
  - **Watch for.** Halfwidth katakana and their voiced marks combine; add `replace=U+3000>U+0020` to turn the ideographic space into a space. The sesame dots U+FE45 and U+FE46 have no mapping, the dashed and wavy lines U+FE49 to U+FE4F are `<compat>`, and the vertical kana digraphs such as U+309F are letters: all stay, and only `nfkc` folds the lines and digraphs
- **`nfkc`**
  - **What it does.** Applies every compatibility mapping, then NFC
  - **Watch for.** Folds ligatures (U+FB01 to `fi`), but also NO-BREAK SPACE to a space, superscripts to digits (`m²` to `m2`), `™` to `TM`, fractions to digits around U+2044, and Arabic presentation forms to letters. It rewrites Korean compatibility jamo as conjoining jamo, so `ㅋㅋ` (U+314B U+314B), ordinary Korean slang, becomes two leading consonants with no vowel (U+110F U+110F); and it turns FULLWIDTH TILDE U+FF5E, a Japanese range mark as in `月～金`, into ASCII `~`
- **`ascii-punctuation`**
  - **What it does.** Replaces curly quotation marks and apostrophes with `'` and `"`, figure and en dashes with `-`, the em dash with `--`, as in plain-text email and TeX, and the ellipsis with `...`
  - **Watch for.** Leaves guillemets, primes, the minus sign and the hyphens U+2010 and U+2011, which `hyphen-variants` repairs

The `ascii-punctuation` table is `ASCII_PUNCTUATION` in the transform module: U+2012, U+2013, U+2014, U+2018, U+2019, U+201A, U+201C, U+201D, U+201E and U+2026. [`ASCII_PUNCTUATION` in transform/mod.rs](../src/transform/mod.rs)

- **`U+XXXX`, joined by `+`**: Those scalars, such as `U+0009+U+2028`
- **`controls`**: Every control character (category `Cc`), line endings included
- **`controls-except-line-endings`**: Every control character except LF and CR
- **`controls-except-tab-line-endings`**: Every control character except TAB, LF and CR
- **`direction-controls`**: Embeddings, overrides, isolates and their terminators (U+202A..U+202E, U+2066..U+2069)
- **`direction-marks`**: U+200E, U+200F and U+061C, wherever they are
- **`invalid-tags`**: Each run of tag characters that is not a valid flag tag sequence, as one unit, so hidden tag text goes whole
- **`unexpected-invisibles`**: What `invisibles` matches: joiners in their scripts, emoji sequences and registered variation sequences are kept, and so are a U+FEFF inside the text and a joiner or zero-width space in a spelling whose purpose is unresolved, such as a non-joiner after a Malayalam chillu, which a person must judge; a scalar selector such as `U+FEFF` removes them

There is no operation that removes everything a policy refuses, because a refusal can name a whole word, a length or a repertoire that no deletion fixes. There is no dehyphenation of line-end hyphens, which needs a dictionary and a language; no lossy decoding; and no emoji removal.

## Suggested cleaning

The suggestion is decided once, in the library, so the command, the debugger and any other client propose the same thing. `suggest_cleaning` takes the input, the policy, its refusal and the call's `Options`, and gives:

- a recipe for what an operation fixes: a control at the start or end of a line, an object replacement character, a blank substitute or a word joiner is removed; a control inside a line, a tab or BELL is replaced with a space and VERTICAL TAB and the line and paragraph separators with a line feed; C1 control characters (`U+0080` to `U+009F`, including NEL) are never removed or replaced automatically and instead offer per-code-page `--replace` mappings for Windows-1252 and code page 850 as a manual choice; direction controls, hidden tag text and unexpected invisible characters go by their selectors; full-width forms, styled letters, doubled spaces and line breaks the policy refuses get `fold-width`, `nfkc`, `collapse-spaces` and a space, and so do the vertical, small, fullwidth and halfwidth forms a writing-system pack refuses, which `fold-width` turns into the punctuation and letters the pack admits; a ligature the policy refuses is spelled as letters, and nothing the policy accepts is changed;
- a repair the policy can make itself (`repairs`): where the policy refuses U+00B4 ACUTE ACCENT, by a pack or by `apostrophe-variants=reject`, and some U+00B4 stands between two letters, typed there for an apostrophe as in `don\u{00B4}t`, the command adds `--repair apostrophe-variants`, which writes each such accent as U+2019 and leaves every other accent refused, since elsewhere it is the accent itself;
- a different byte-order-mark reading for a U+FEFF at the very start of a file's bytes, its encoding signature, as `--bom strip`; in a string, such as copied text, a U+FEFF is an invisible character like any other;
- the cases a person must judge: a refused direction mark controls reading order, so it gets no removal but the repair to choose on purpose, or under a policy that repairs nothing, such as `source`, the check with marks permitted for reviewed localization data; a byte-order mark before `#!`, which stops the script from running, gets advice to save the file without it; a byte-order mark inside the text, which can be an old no-break space or the signature of a joined file, gets advice to use U+2060 WORD JOINER where the line must not break or to remove it with `U+FEFF`, and no selector of the recipe removes it; so does a joiner or zero-width space in a spelling whose purpose is unresolved, which gets advice to check the word with someone who writes the language;
- each control it replaces with a space because it stands inside a line, with where it first does, how many times, and the character it often stands for, `]` for END OF TEXT;
- what trying it gave: accepted, still refused with the refusal that names what no operation fixes, such as a word in another writing system, or not tried within the caps.

A refusal keeps its first 64 violations, but a selector takes every occurrence of its scalars. The suggestion therefore checks each operation against the whole text: a control that stands inside a line anywhere, even past the 64th violation, is replaced with a space everywhere. It then tries the proposal under the policy and, while the policy still refuses something an operation fixes, adds that operation and tries again, at most four times. Where the caps do not allow the whole text to be checked, it proposes no recipe and says so. [`suggest_cleaning` in transform/suggest.rs](../src/transform/suggest.rs) · [transform_suggest.rs](../tests/transform_suggest.rs)

## Recipes for copied text

Check copied text against the field's policy first, and run what its refusal suggests: the suggestion covers what the policy refuses, and only that. Ligatures, curly quotes, dashes and the ellipsis are the writer's choice, not the policy's, so add `--nfkc` or `--ascii-punctuation` yourself where you want them. The Markdown policy here is `prose` allowing TAB, keeping line-end spaces (which CommonMark reads as a hard break) and repairing soft hyphens and hyphen variants: `--policy prose --permit controls-except-lf --reject controls-except-tab-lf --repair soft-hyphens --repair hyphen-variants --permit line-end-whitespace`. It leaves NO-BREAK SPACE and NARROW NO-BREAK SPACE as they are, since French puts them before `:`, `;`, `?` and `!` and inside quotation marks, where an ordinary space would let a line break. The commit policy is the same without the last `--permit`, so it trims line-end spaces. The plain CommonMark body policy in [Destination configurations](destinations.md) changes only `line-end-whitespace` from `prose`. The label entries check the first line, as a label field receives it: `label` refuses a multiline text for its line breaks, and its suggestion then joins the lines with `--replace U+000A=SPACE --collapse-spaces`. [The cases with every change in transform_cleanup.rs](../tests/transform_cleanup.rs) · [The same cases through the command in transform_cli.rs](../tests/transform_cli.rs)

- **PDF (U+0003 for `]` inside a line, FORM FEED, ligatures, doubled spaces):**
  - **Markdown or commit message:** `--remove U+000C --replace U+0003=SPACE` (use `=U+005D` for `]`); add `--nfkc --collapse-spaces`.
  - **Label, first line:** nothing refused; the policy repairs the ligatures.
- **Word (U+2028, curly quotes, dashes):**
  - **Markdown or commit message:** `--replace U+2028=LF`; add `--ascii-punctuation` for a commit message.
  - **Label, first line:** nothing refused; add `--ascii-punctuation`.
- **Word line break and table cells (VERTICAL TAB, BELL):**
  - **Markdown or commit message:** `--replace U+0007=SPACE --replace U+000B=LF`.
  - **Label:** `--replace U+0007=SPACE --replace U+000B=LF --replace U+000A=SPACE --collapse-spaces`.
- **Web (TAB, en dash, ellipsis):**
  - **Markdown or commit message:** nothing refused (both allow TAB; under plain `prose`, `--replace U+0009=SPACE`); add `--ascii-punctuation` for a commit message.
  - **Label, first line:** nothing refused; add `--ascii-punctuation`.
- **Email (em dash):**
  - **Markdown or commit message:** nothing refused; add `--ascii-punctuation` for a commit message.
  - **Label, first line:** nothing refused.
- **Spreadsheet row (TAB between cells):**
  - **Markdown or commit message:** nothing refused (under plain `prose`, `--replace U+0009=SPACE`).
  - **Label:** `--replace U+0009=SPACE`.

A tab or BELL between cells becomes a space, so the cells stay apart; removing it would glue them, and the change list would say the control may have stood for a character. A control at the end of a cell or line stood for nothing, and the suggestion removes it. The line-end hyphen in `con-` + LF + `trol` stays: no operation joins words. A spreadsheet cell keeps its leading space under the Markdown and commit policies, which keep indentation; `label` trims it.

## The change view

`changes::changes(original, accepted, options)` lists what admission's repairs changed, `changes::cleaned_changes` what a cleaning changed, transforms and repairs together, and `changes::proposed_changes` what a transform alone proposed. Each change gives its range in the original and in the result, the replaced and replacing text, the operations and rules that contributed, and a precision:

- `exact`: one edit of one operation or repair rule;
- `composed`: edits of several steps that overlap, such as a CR that `cr` made LF and `outer-whitespace` then trimmed, which cannot be divided between them;
- `coarse`: the text from the first difference to the last, when the precise list does not fit the storage cap.

A change that removed control characters inside a line, touching a character other than a space, says it may have stood for a character, and quotes the text around it, with the control marked `[[...]]`, so you can tell what it stood for (`Change::may_stand_for_character` in Rust, `"may_stand_for_character": true` in the JSON record): the U+0003 in `[3` END OF TEXT ` on` stood for `]`, and a removed tab or BELL glues the cells it separated. A control beside a line break or an end of the text, or replaced rather than removed, is not marked.

Changes are in position order and their original ranges do not overlap. Applying them in order to the original gives the result exactly; the view is neither unique nor minimal. The view is derived from the records, and the transform history and the repair ledger, which keep each step in the order it ran, stay authoritative. In Rust, original ranges are UTF-8 bytes of the decoded input. The bindings give them in their own string's units: code points in Python and UTF-16 code units in JavaScript. [Where ranges point](../../text-policy-ffi/README.md#where-ranges-point) · [changes_invariant.rs](../tests/changes_invariant.rs)

## Recipe text

A recipe's experimental text form names the edition and the operations in order, separate from the `tp1:` policy string:

```text
tx-experimental-1:u18.0r1:remove=U+000C,replace=U+0003>U+005D,replace=U+2028>U+000A,collapse-spaces
```

Only the canonical spelling parses: scalars in upper case and, in a selector, in scalar order. A recipe holds at most 64 operations, and a scalar list or replacement at most 64 scalars.

## Compatibility tables

`nfkc` and `fold-width` use tables that the policy table generator makes from the edition's pinned `UnicodeData.txt`, and the gate reproduces them byte for byte. They exist for edition `u18.0r1`; another edition gives an `Unavailable` error for those two operations. A test checks `nfkc` against the `unicode-normalization` crate for every scalar. [Regenerate the tables](../tools/README.md#regenerate-the-tables) · [transform_tables.rs](../tests/transform_tables.rs) · [UnicodeData.txt](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt)
