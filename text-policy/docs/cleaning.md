# Clean text before admission

When a policy refuses text that its author wants changed, such as END OF TEXT (U+0003) from a PDF, a LINE SEPARATOR (U+2028) from Word or a tab from a spreadsheet, transform it and check the result: `text-inspect clean --policy prose@1 --remove U+0003+U+000C draft.txt` previews each change, and `-o clean.txt` or `--in-place` writes the text once the policy accepts it. A refusal from `text-inspect --policy` prints the `clean` command that would remove or replace what it names, where one exists. Cleaning is experimental: its operations, recipe form and change view may change in a later release. [Policies](policies.md) · [What each preset leaves alone](policies.md#what-each-preset-leaves-alone) · [Inspector guide](inspector.md#clean-text)

```sh
text-inspect clean --policy prose@1 --remove U+0003+U+000C draft.txt
text-inspect clean --policy prose@1 --replace U+2028=LF -o clean.txt draft.txt
```

```text
draft.txt: prose@1: accepted after cleaning: 3 changes (the output differs)
draft.txt:2:25: change[--remove U+0003+U+000C]: removed U+0003 END OF TEXT; may have stood for a character, in "... system was tuned [1[[\u{0003}]] and the effect of ..."; consider --replace
draft.txt:4:1: change[--remove U+0003+U+000C]: removed U+000C FORM FEED (FF)
draft.txt:4:43: change[line-end-whitespace@1]: removed 2 x U+0020 SPACE
  preview only: nothing written; add -o PATH or --in-place to write the accepted text
```

Each line names who made the change: the transform you asked for, as you typed it, or the policy's own repair. A removed control that stood inside a line, such as the END OF TEXT above, which stood for a `]`, says it may have stood for a character; replace it with what it stood for instead, as `--replace U+0003=U+005D`. The transforms run in the order you give them, except `--collapse-spaces`, which runs last, and the policy's repairs run after them. A recipe with no operations previews the policy's own repairs. In Rust, call `text_policy::transform::clean` with a recipe and the field's policy: it gives accepted text only when the policy accepts the whole transformed text, and otherwise the refusal. The C library and the Python and JavaScript bindings offer the same calls, and the debugger's Clean a copy card cleans pasted text live, copying it as accepted only when the field accepts it. [C, Python and JavaScript](../../text-policy-ffi/README.md) · [Debugger](../../web/README.md#clean-a-copy)

```rust
use text_policy::changes::cleaned_changes;
use text_policy::transform::{Operation, Recipe, Selector, clean};
use text_policy::{Edition, Options, PolicyBuilder, PresetId};

fn paste(pasted: &str) -> Result<(), Box<dyn std::error::Error>> {
    let edition = Edition::U18_0_2026;
    let policy = PolicyBuilder::new(edition).preset(PresetId::PROSE_V1).build()?;
    let recipe = Recipe::new(edition, vec![
        Operation::Remove(Selector::ControlsExceptTabAndLineEndings),
        Operation::Replace(Selector::scalars(['\u{2028}']).ok_or("empty")?, "\n".into()),
    ])?;
    let options = Options::for_max_input(64 * 1024);
    let cleaned = clean(&recipe, &policy, pasted, &options)?;
    if let Some(changes) = cleaned_changes(&cleaned, &options) {
        for change in changes?.iter() {
            println!("{:?} {:?} -> {:?}", change.original_range(), change.removed(), change.replacement());
        }
    } else {
        // The policy still refuses something; its locations are in cleaned.transformed().as_str().
        println!("{:?}", cleaned.refused());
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

| Operation | What it does | Watch for |
| --- | --- | --- |
| `remove=SELECTOR` | Deletes each match | Deleting a character between two letters joins them. A control inside a line often stood for a character: U+0003 for a `]` in text copied from a PDF, BELL between table cells, a tab between columns. The change view marks each such removal (`may_stand_for_character`); consider `replace=U+0009>U+0020` or the character it stood for instead |
| `replace=SELECTOR>SCALARS` | Writes the replacement in place of each match | Adjacent matches each get one |
| `collapse-spaces` | Replaces each run of spaces that holds two or more with one U+0020 SPACE. The spaces are U+0020, the no-break and width spaces that `space-variants@1` replaces and U+3000; the run also takes in the soft hyphens, zero-width spaces and other invisible characters that the policy's repairs would delete between them, so `a` SPACE ZERO WIDTH SPACE SPACE `b` becomes `a b` in one run, and running it again changes nothing | Runs last; a single space beside an invisible character is left to the policy's repairs |
| `fold-width` | Applies the Unicode `<wide>` and `<narrow>` mappings, then NFC, except that IDEOGRAPHIC SPACE (U+3000) stays, as `width-forms@1` lets it | Halfwidth katakana and their voiced marks combine; add `replace=U+3000>U+0020` to turn the ideographic space into a space |
| `nfkc` | Applies every compatibility mapping, then NFC | Folds ligatures (U+FB01 to `fi`), but also NO-BREAK SPACE to a space, superscripts to digits (`m²` to `m2`), `™` to `TM`, fractions to digits around U+2044, and Arabic presentation forms to letters. It rewrites Korean compatibility jamo as conjoining jamo, so `ㅋㅋ` (U+314B U+314B), ordinary Korean slang, becomes two leading consonants with no vowel (U+110F U+110F); and it turns FULLWIDTH TILDE U+FF5E, a Japanese range mark as in `月～金`, into ASCII `~` |
| `ascii-punctuation` | Replaces curly quotation marks and apostrophes with `'` and `"`, figure and en dashes with `-`, the em dash with `--`, as in plain-text email and TeX, and the ellipsis with `...` | Leaves guillemets, primes, the minus sign and the hyphens U+2010 and U+2011, which `hyphen-variants@1` repairs |

The `ascii-punctuation` table is `ASCII_PUNCTUATION` in the transform module: U+2012, U+2013, U+2014, U+2018, U+2019, U+201A, U+201C, U+201D, U+201E and U+2026. [`ASCII_PUNCTUATION` in transform/mod.rs](../src/transform/mod.rs)

| Selector | Matches |
| --- | --- |
| `U+XXXX`, joined by `+` | Those scalars, such as `U+0009+U+2028` |
| `controls` | Every control character (category `Cc`), line endings included |
| `controls-except-line-endings` | Every control character except LF and CR |
| `controls-except-tab-line-endings` | Every control character except TAB, LF and CR |
| `direction-controls` | Embeddings, overrides, isolates and their terminators (U+202A..U+202E, U+2066..U+2069) |
| `direction-marks` | U+200E, U+200F and U+061C, wherever they are, including the marks at the start or end of the text that `direction-marks@1` permits |
| `invalid-tags` | Each run of tag characters that is not a valid flag tag sequence, as one unit, so hidden tag text goes whole |
| `unexpected-invisibles` | What `invisibles@1` matches: joiners in their scripts, emoji sequences and registered variation sequences are kept |

There is no operation that removes everything a policy refuses, because a refusal can name a whole word, a length or a repertoire that no deletion fixes. There is no dehyphenation of line-end hyphens, which needs a dictionary and a language; no lossy decoding; and no emoji removal.

## Recipes for copied text

These recipes give the accepted text a writer wanted from typical copied text. The Markdown policy is `prose@1` allowing TAB and keeping line-end spaces (which CommonMark reads as a hard break) and repairing soft hyphens, space and hyphen variants: `--policy prose@1 --permit controls-except-lf@1 --reject controls-except-tab-lf@1 --repair soft-hyphens@1 --repair space-variants@1 --repair hyphen-variants@1 --permit line-end-whitespace@1`. The commit policy is the same without the last `--permit`, so it trims line-end spaces. For French, or any text that puts a NO-BREAK SPACE or NARROW NO-BREAK SPACE before `:`, `;`, `?` or `!` or inside quotation marks, leave out `--repair space-variants@1`: it turns those spaces into ordinary ones, which lets a line break there. [The cases with every change in transform_cleanup.rs](../tests/transform_cleanup.rs) · [The same cases through the command in transform_cli.rs](../tests/transform_cli.rs)

| Source | Markdown or commit message | Label (`label@1`) |
| --- | --- | --- |
| PDF: U+0003, FORM FEED, ligatures, doubled spaces | `--remove controls-except-tab-line-endings --nfkc --collapse-spaces` | `--nfkc` |
| Word: U+2028, curly quotes, dashes | `--replace U+2028=LF`; add `--ascii-punctuation` for a commit message | `--ascii-punctuation` |
| Word line break and table cell: VERTICAL TAB, BELL | `--replace U+000B=LF --remove U+0007` | None needed |
| Web: TAB, en dash, ellipsis | None needed, since both policies allow TAB; `--replace U+0009=SPACE` under plain `prose@1`; add `--ascii-punctuation` for a commit message | `--ascii-punctuation` |
| Email: em dash | None needed; `--ascii-punctuation` for a commit message | None needed |
| Spreadsheet cell: TAB | `--remove U+0009` | None needed |

These samples end each cell with its control, so removing it loses nothing. Where a tab or BELL separates two cells or columns, as in `Ada` TAB `Analyst`, replace it instead, with `--replace U+0009=SPACE` or `--replace U+0007=SPACE`; removing it glues the cells, and the change list says the control may have stood for a character. The line-end hyphen in `con-` + LF + `trol` stays: no operation joins words. A spreadsheet cell keeps its leading space under the Markdown and commit policies, which keep indentation; `label@1` trims it.

## The change view

`changes::changes(original, accepted, options)` lists what admission's repairs changed, `changes::cleaned_changes` what a cleaning changed, transforms and repairs together, and `changes::proposed_changes` what a transform alone proposed. Each change gives its range in the original and in the result, the replaced and replacing text, the operations and rules that contributed, and a precision:

- `exact`: one edit of one operation or repair rule;
- `composed`: edits of several steps that overlap, such as a CR that `cr@1` made LF and `outer-whitespace@1` then trimmed, which cannot be divided between them;
- `coarse`: the text from the first difference to the last, when the precise list does not fit the storage cap.

A change that removed control characters inside a line, touching a character other than a space, says it may have stood for a character, and quotes the text around it, with the control marked `[[...]]`, so you can tell what it stood for (`Change::may_stand_for_character` in Rust, `"may_stand_for_character": true` in the JSON record): the U+0003 in `[3` END OF TEXT ` on` stood for `]`, and a removed tab or BELL glues the cells it separated. A control beside a line break or an end of the text, or replaced rather than removed, is not marked.

Changes are in position order and their original ranges do not overlap. Applying them in order to the original gives the result exactly; the view is neither unique nor minimal. The view is derived from the records, and the transform history and the repair ledger, which keep each step in the order it ran, stay authoritative. In Rust, original ranges are UTF-8 bytes of the decoded input. The bindings give them in their own string's units: code points in Python and UTF-16 code units in JavaScript. [Where ranges point](../../text-policy-ffi/README.md#where-ranges-point) A test applies the view to 20,000 seeded strings of up to nine characters drawn from 20 that copied text often carries, such as NO-BREAK SPACE, ZERO WIDTH SPACE, CR, a byte-order mark and a combining accent, under each of `label@1` and `prose@1`; 2,590 of the 7,756 `label@1` inputs it repaired have repairs whose ledger sources overlap. It also applies the view to 20,000 random recipes followed by admission. [changes_invariant.rs](../tests/changes_invariant.rs)

## Recipe text

A recipe's experimental text form names the edition and the operations in order, separate from the `tp1:` policy string:

```text
tx-experimental-1:u18.0.0-e18.0-cldr49-r1:remove=controls-except-tab-line-endings,replace=U+2028>U+000A,collapse-spaces
```

Only the canonical spelling parses: scalars in upper case and, in a selector, in scalar order. A recipe holds at most 64 operations, and a scalar list or replacement at most 64 scalars.

## Compatibility tables

`nfkc` and `fold-width` use tables that the policy table generator makes from the edition's pinned `UnicodeData.txt`, and the gate reproduces them byte for byte. They exist for edition `u18.0.0-e18.0-cldr49-r1`; another edition gives an `Unavailable` error for those two operations. A test checks `nfkc` against the `unicode-normalization` crate for every scalar. [Regenerate the tables](../tools/README.md#regenerate-the-tables) · [transform_tables.rs](../tests/transform_tables.rs) · [UnicodeData.txt](../../bounded-unicode/tools/ucd-18.0.0/UnicodeData.txt)
