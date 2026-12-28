# Admit text in Rust and read the evidence

`Policy::admit(input, &caps)` returns `Ok(Admission::Pass(accepted))`, `Ok(Admission::Refuse(refused))` or `Err(OperationError)`. Publish `accepted.as_str()` and nothing else: a refusal's violations and diagnostic explain the decision, and an error means no decision was made. The evidence borrows the result it came from and allocates nothing until you collect it. [Quick start](../README.md#use-it-in-rust) · [`Policy::admit` in policy.rs](../src/policy.rs) · [Admission stages](../spec/core-1.md#evaluation-stages)

| Result | Meaning | What to do |
| --- | --- | --- |
| `Ok(Admission::Pass(accepted))` | The policy accepts the text, repaired or not | Publish `accepted.as_str()` |
| `Ok(Admission::Refuse(refused))` | The policy refuses the text | Publish nothing; show the violations |
| `Err(OperationError::InputTooLarge { limit, size })` | The input is longer than the input cap and was not read | Publish nothing; no decision was made. Say the text is too large to check, with `error.resource_failure()` |
| `Err(OperationError::Capacity { resource, limit })` | The call needed more output or storage than its cap | Publish nothing; no decision was made |
| `Err(OperationError::AllocationFailed)` or `Err(OperationError::Internal)` | An allocation or an internal check failed | Publish nothing; no decision was made |

Admission runs strict decoding, each repair the policy selects with that repair's structural checks, a check of the candidate the repairs leave, canonical normalization (NFC) when the policy repairs `non-nfc`, and a check of the output. It stops at the first check that fails and reports every violation there; it never repairs or normalizes a refused text to look for more. In `InputTooLarge`, `limit` is the input cap and `size` the input's length in bytes, an `Option<u64>` that is `None` only when the caller stopped reading past the cap. [Refusals](../spec/core-1.md#refusals)

**Exact where stored, floating where typed.** Stored, compared and machine-read names (pins, JSON, JSONL, SARIF, digests, vectors and `from_id`) are exact: every rule and pack carries `@N`, and every edition is `u<major>.<minor>r<rev>` (for example `emoji@1`, `u18.0r1`). Names typed or read by people (short forms, CLI flags, presets, debugger inputs, `--edition`, human text output and Rust constants such as `RuleId::EMOJI`) float to the latest version this build has; when a v2 ships, `RuleId::EMOJI` moves to it and `RuleId::EMOJI_V1` is added for version 1. Letting a bare name mean version 1 forever repeats Finlex's mistake, where `foolaw` returns the original enactment while `foolaw@yyyymmdd` names a version, so readers silently get stale text. [Policy string 1](../spec/policy-string-1.md)

## What borrows what

| Value | Borrows from | Allocates when read |
| --- | --- | --- |
| `Admission<'a>`, `Accepted<'a>` | The input, while the accepted text is the input's own UTF-8 spelling | `try_into_owned()` copies it, failing with `OperationError::AllocationFailed` rather than aborting |
| `accepted.repairs()`, a `&RepairLedger` | The `Accepted` | No |
| `Repair<'_>`, from `repairs().iter()` or `repairs().get(i)` | The ledger | No |
| `repair.replacement()`, a `&str` | The ledger | No |
| `repair.source()`, an `Attribution<'_>` | The ledger | No |
| `violation.location()`, a `Location<'_>` | The `Refused` | No |
| `Spans<'_>` inside `Disjoint`, and `spans.iter()` | Whatever holds the attribution or location | No; collect the ranges to keep them |

`accepted.as_str()` and `accepted.into_cow()` borrow from the input when it was a `&str` or UTF-8 bytes and no repair changed it, a stripped byte-order mark included. Repaired text and text decoded from UTF-16 are owned. [`Accepted` in admission.rs](../src/admission.rs) · [`Repair` in ledger.rs](../src/ledger.rs) · [`Spans` in coordinates.rs](../src/coordinates.rs)

## Coordinates

Every range is half-open and zero-based. Ranges into the text the caller holds are in that text's units; only `Repair::before` counts UTF-8 bytes of an intermediate text. [Coordinate units for every binding](../spec/core-1.md#coordinate-units)

| Range | Counts |
| --- | --- |
| `Violation::location`, `Repair::source`, `IngressInfo::consumed_signature`, `EncodingFailure::location`, and inspection locations | The original input: bytes of a `&str` or of UTF-8, UTF-16LE or UTF-16BE bytes, or code units of `Input::utf16_units` |
| `Repair::surviving` | UTF-8 bytes of `accepted.as_str()` |
| `Repair::before` | UTF-8 bytes of the text that repair's pass read: the decoded input for the first pass, the previous pass's output after it |

`accepted.ingress().offset_unit()` and `refused.ingress().offset_unit()` say which original unit applies. A `Location` is `Exact` (one range), `Disjoint` (two to 16 ranges, `MAX_LOCATION_SPANS`), `Covering` (one conservative range over everything that may have contributed, also used for more than 16 ranges) or `WholeField` (a length limit). An `Attribution` is `Exact`, `Disjoint` or `Covering`. Both enums are exhaustive: a `match` names every variant. [`Location` and `Attribution` in coordinates.rs](../src/coordinates.rs)

## Read repairs made over several passes

Each repair rule runs as its own pass, in a fixed order from `cr` to `non-nfc`, and adjacent edits of one pass are one repair. Here `label` gets a name pasted after a no-break space, a zero-width space and another no-break space, with a no-break space inside the name:

```rust
use text_policy::{Admission, Attribution, Edition, Options, PolicyBuilder, PresetId};

let label = PolicyBuilder::new(Edition::U18)
    .preset(PresetId::LABEL)
    .build()?;
// Call `.refuse_hidden_deletions()` after `.preset(...)` (and before explicit `.action(...)` overrides)
// to turn hidden-character deletion repairs into refusals while keeping substituting and
// whitespace-trimming repairs; store the resulting pinned `tp1:` string rather than a preset name
// to freeze the policy.
let original = "\u{00A0}\u{200B}\u{00A0}Ada\u{00A0}Lovelace";
let Admission::Pass(accepted) = label.admit(original, &Options::for_max_input(1024))? else {
    unreachable!("label accepts this name");
};
assert_eq!(accepted.as_str(), "Ada Lovelace");

for repair in accepted.repairs() {
    let from: Vec<&str> = match repair.source() {
        Attribution::Exact(range) | Attribution::Covering(range) => vec![&original[range]],
        // Borrowed from the ledger: iterating allocates nothing.
        Attribution::Disjoint(spans) => spans.iter().map(|range| &original[range]).collect(),
    };
    let kept = repair.surviving().map(|range| &accepted.as_str()[range]);
    println!(
        "{} replaced bytes {:?} of its pass's input with {:?}; from {:?}; survives as {:?}",
        repair.rule(), repair.before(), repair.replacement(), from, kept,
    );
}
```

```text
paste-debris replaced bytes 2..5 of its pass's input with ""; from ["\u{200b}"]; survives as None
space-variants replaced bytes 0..4 of its pass's input with "  "; from ["\u{a0}", "\u{a0}"]; survives as None
space-variants replaced bytes 7..9 of its pass's input with " "; from ["\u{a0}"]; survives as Some(" ")
outer-whitespace replaced bytes 0..2 of its pass's input with ""; from ["\u{a0}", "\u{a0}"]; survives as None
```

`paste-debris` deleted the zero-width space, which brought the two no-break spaces together, so `space-variants` replaced them in one repair whose source is disjoint: bytes `0..2` and `5..7` of the original, with the deleted space between them. `outer-whitespace` then trimmed that replacement, and its source is the same two ranges. A deletion never survives, and the two spaces `space-variants` wrote did not survive either; `surviving()` returning `None` does not by itself mean that nothing survived.

Replay the passes in order, applying each pass's `before` ranges to that pass's input without shifting them, to rebuild the accepted text. Replay checks reconstruction, not authorization: only evaluating the policy again shows that these were the repairs it authorizes. text-policy does not move a caller's own ranges, such as mentions or links, through repairs; the records give each pass's replaced ranges and replacements, which is what carrying a range through them needs. [Repair replay](../spec/core-1.md#repair-replay) · [Provenance and surviving spans](../spec/core-1.md#provenance-and-surviving-spans)

## Check UTF-16 text

Pass JavaScript, Java or Windows strings as `Input::utf16_units`. Original locations then count UTF-16 code units, and each code unit counts two bytes against the input cap:

```rust
use text_policy::{Admission, Attribution, Edition, Input, Location, OffsetUnit, Options, PolicyBuilder, PresetId};

let label = PolicyBuilder::new(Edition::U18)
    .preset(PresetId::LABEL)
    .build()?;
// The emoji takes two code units, the no-break space one.
let units: Vec<u16> = "\u{1F600}\u{00A0}Ada".encode_utf16().collect();
let caps = Options::for_max_input(2 * 1024); // 1,024 code units

let Admission::Pass(accepted) = label.admit(Input::utf16_units(&units), &caps)? else {
    unreachable!("label accepts this name");
};
assert_eq!(accepted.ingress().offset_unit(), OffsetUnit::Utf16Units);
assert_eq!(accepted.as_str(), "\u{1F600} Ada");
let repair = accepted.repairs().get(0).expect("one repair");
assert_eq!(repair.source(), Attribution::Exact(2..3)); // code units of `units`
assert_eq!(repair.before(), 4..6); // UTF-8 bytes of the pass's input
assert_eq!(repair.surviving(), Some(4..5)); // UTF-8 bytes of the accepted text
assert_eq!(&units[2..3], &[0x00A0]);
assert_eq!(&accepted.as_str()[4..5], " ");

// The same text with a direction control is refused, located in code units too.
let units: Vec<u16> = "\u{1F600}\u{202E}Ada".encode_utf16().collect();
let Admission::Refuse(refused) = label.admit(Input::utf16_units(&units), &caps)? else {
    unreachable!("label refuses U+202E");
};
assert_eq!(refused.violations()[0].location(), Location::Exact(2..3));
```

An unpaired surrogate is refused at decoding with `Reason::InvalidEncoding(EncodingErrorKind::UnpairedHighSurrogate)` or `UnpairedLowSurrogate`, located at its code unit. Raw UTF-16 bytes go in as `Input::utf16_le_bytes` or `utf16_be_bytes`, located in bytes. [Ingress and source coordinates](../spec/core-1.md#ingress-and-source-coordinates)

## Explain a refusal

A refusal holds every violation at the check that failed: exact counts for each rule, the repertoire, each limit and the encoding, and the first 64 violations (`WITNESSES`) in order of their location in the original input. The refused text is kept only when `Options::with_diagnostic(true)` asks for it:

```rust
use text_policy::{Admission, CheckPoint, Edition, Location, Options, PolicyBuilder, PresetId, RuleId, Subject};

let prose = PolicyBuilder::new(Edition::U18)
    .preset(PresetId::PROSE)
    .build()?;
let draft = "Total: 12\u{0003} EUR\r\n"; // END OF TEXT, a control, pasted into a draft
let caps = Options::for_max_input(4096).with_diagnostic(true);

let Admission::Refuse(refused) = prose.admit(draft, &caps)? else {
    unreachable!("prose refuses U+0003");
};
assert_eq!(refused.at(), CheckPoint::Candidate);
assert_eq!(refused.total(), 1);
assert_eq!(refused.count(Subject::Rule(RuleId::CONTROLS_EXCEPT_LF)), 1);
let first = &refused.violations()[0];
assert_eq!(first.location(), Location::Exact(9..10)); // bytes of `draft`
println!("{}", first.reason().describe(prose.edition())); // controls-except-lf matched END OF TEXT

// The diagnostic is the text the failing check saw: here the candidate, after `cr`
// repaired the line ending. It still holds the control. Log it; never publish it.
let diagnostic = refused.diagnostic().expect("asked for, and within the output cap");
assert_eq!(diagnostic.at(), CheckPoint::Candidate);
assert_eq!(diagnostic.text(), "Total: 12\u{0003} EUR\n");
```

The diagnostic looks like a cleaned-up draft, but it is text the policy refused. Show the author the violations, located in what they typed, and keep the original input if you need to explain the decision later. `refused.is_truncated()` says whether violations were left out of `violations()`; `total()` and `counts()` always count all of them. With 100 controls, `violations()` holds 64 and `total()` is 100. Asking for the diagnostic never changes the decision, the violations or the counts, and a diagnostic longer than the output cap is left out rather than turning the refusal into an error. [`Refused` in admission.rs](../src/admission.rs) · [Refusals](../spec/core-1.md#refusals)

### Tell the person what to do

To show a refusal to the person who typed the text, group it with `refused.findings(policy.edition())`, which is experimental: one `Finding` per location, where the record can list several violations for one character. A zero width space in a name that rejects `paste-debris` is one finding with three reasons, not three problems. Each finding gives its location in the input's units, its primary reason (the first in catalogue order) and the others, the character with its Unicode name, and `explanation()`, a sentence on what was found and one on what to do from the shared catalogue. `refused.checks_not_run(&policy)` names the checks of the policy that the refusal never reached, because admission stops at the first stage that fails, so a form can say that length was not checked yet instead of implying the text meets it. A check appears only when the policy has it: `repairs` only when a later repair pass did not run, `rules` only with a rejected rule or a pack, `normalization` only when the policy repairs `non-nfc`, and `limits` only with a length bound. An empty set means nothing the policy checks was skipped:

```rust
use text_policy::{Admission, Check, Edition, LimitBounds, Options, PolicyBuilder, PresetId, Unit, catalogue};

let name = PolicyBuilder::new(Edition::U18)
    .preset(PresetId::LABEL)
    .limit(Unit::Graphemes, LimitBounds { min: Some(1), max: Some(20) })
    .build()?;
let typed = "Al\u{202E}ice and a long tail of text"; // a direction override, and 30 graphemes
let Admission::Refuse(refused) = name.admit(typed, &name.options_for_input(1024))? else {
    unreachable!("label refuses U+202E");
};
let findings = refused.findings(name.edition());
assert_eq!(findings.len(), 1); // bidi-controls and invisibles at bytes 2..5
let finding = findings.get(0).expect("one finding");
let explanation = finding.explanation().expect("a reason");
println!("{} at {:?}: {}", finding.name().unwrap_or_default(), finding.location(), explanation.explanation);
println!("{}", explanation.next_step); // Remove the direction control: ...
println!("Your name {}.", explanation.found); // Your name contains a direction control.
assert!(refused.checks_not_run(&name).contains(Check::Limits));
println!("{}", catalogue::check(Check::Limits).explanation); // The text was not checked against ...
```

The catalogue's English text can change in any release, so store and compare its IDs, never its sentences, and key your own translations by them: a rule's ID, and for any other reason `kind:member` as the record spells it, such as `limit:max` or `repertoire:unsupported_spelling` (`catalogue::reason_id`). The record's numbers fill in the rest, as "81 UTF-16 units; maximum 80". To write your own sentence, use the entry's `noun`, a phrase such as "an invisible character", and `found`, which completes a sentence whose subject is the text or the field: "Your display name" followed by "contains an invisible character" or "is longer than this field allows". `catalogue::rule`, `preset`, `pack`, `unit`, `check`, `resource` and `review_reason` give each entry's text, `catalogue::explain(id)` looks one up by ID, and `catalogue::write_json` writes all of it with the installed editions, the form the C, Python and JavaScript bindings return. Some findings get a more specific explanation than their rule's: a rule's match of U+FEFF at the very start of the input gets `signature:byte_order_mark`, which says to strip it as the encoding signature, and one elsewhere `signature:byte_order_mark_inside_text`; a line-end trim that would attach a character to the one before it gets `repair_conflict:attached_after_whitespace`; and a match whose kind says more than its rule, such as a repeated word break, gets a `match:` entry. A repair that would change how the characters around it combine names the character it would remove or replace in `finding.edited()`, with its location; the finding's location gives the neighbors. [`Refused::findings` in diagnostics.rs](../src/diagnostics.rs) · [catalogue.rs](../src/catalogue.rs) · [Policy catalogue source](../catalogue.toml)

## Set resource caps

Build caps with `policy.options_for_input(max_input_bytes)` from the longest input the entry point accepts, counting two bytes per UTF-16 code unit, and never from the length of the input at hand. It is `Options::for_max_input(max_input_bytes)`, with a lower output cap for a policy that repairs nothing. An input over the cap is not read: `OperationError::resource_failure()` gives the resource, its maximum, a lower bound on what the call needed and, for the input, its exact length, so the application can say "too large to check, maximum 64 KiB" rather than report a length violation it never measured. A length violation is a refusal, measured on the accepted text. `with_input_bytes`, `with_output_bytes` and `with_storage_bytes` change one cap. A cap is not part of a policy: any caps under which a call finishes give the same decision, violations, counts, accepted text and repairs. The cap table gives what each cap bounds, its default and the error when it is too small. [Enforced limits](guarantees.md#enforced-limits)

Admit each field of a multi-field request with its own call, and keep any limit on the request as a whole in your own code. To stop a call after a deadline, run it where you can stop it. [Deadlines](guarantees.md#failures-and-deadlines)

## Choose a count

`accepted.counts()` gives the lengths of the accepted text, and a policy's length limits count the same text. Match the unit to what the receiving field counts. Grapheme clusters follow the edition's Unicode version. The example is the woman scientist emoji: WOMAN (U+1F469) and MICROSCOPE (U+1F52C) joined by ZERO WIDTH JOINER (U+200D).

| `Unit` | Counts | `\u{1F469}\u{200D}\u{1F52C}` |
| --- | --- | ---: |
| `Bytes` | UTF-8 bytes | 11 |
| `Scalars` | Unicode scalar values, as Rust `char`s | 3 |
| `Utf16Units` | UTF-16 code units, as HTML `maxlength` counts | 5 |
| `Graphemes` | Extended grapheme clusters, such as a letter with its accents | 1 |

Pick the unit from the interface that stores or shows the text, not from the language or database alone: each counts in more than one way.

| What the destination limits | `Unit` | Examples |
| --- | --- | --- |
| UTF-8 storage or a byte-oriented protocol | `Bytes` | PostgreSQL `octet_length()`; MySQL `LENGTH()` and index key prefixes; SQL Server `varchar(n)` with a UTF-8 collation; Oracle `VARCHAR2(n BYTE)`, the default; Rust `str::len()`; Go `len(s)` on a string |
| Unicode code points | `Scalars` | PostgreSQL `varchar(n)` and `char_length()`; MySQL `VARCHAR(n)` with `utf8mb4` and `CHAR_LENGTH()`; Oracle `VARCHAR2(n CHAR)`; SQLite `length()`; Python `len(s)` on a `str`; Rust `chars().count()` |
| UTF-16 code units | `Utf16Units` | JavaScript `s.length`; HTML `maxlength`; Java `String.length()`; C# `string.Length`; SQL Server `nvarchar(n)`, which counts byte pairs |
| Characters as a reader perceives them | `Graphemes` | Swift `String.count`; JavaScript `Intl.Segmenter` with `granularity: "grapheme"`; a visible character limit in a form |

MySQL's `utf8mb3`, the older `utf8`, stores only characters up to U+FFFF, so it refuses or cuts an emoji whatever the count; no unit or rule checks for it. Use `utf8mb4`, or refuse characters above U+FFFF where the adapter writes to the column.

NFC changes counts in both directions: it composes, decomposes and reorders. Of 997 Hindi sentences in the multilingual corpus, 90 change under NFC and 88 grow, because NFC decomposes the nukta letters U+0958 to U+095F into a letter and U+093C. Limits count the accepted text, after NFC, so set them on what the destination receives. [Normalization and lines](policies.md#normalization-and-lines)

A length limit refuses with `Reason::Limit { unit, direction, bound, actual }` for each bound the output violates, a maximum and a minimum at once included. [Default grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)

## Inspect a text (experimental)

To learn what in a text deserves a reader's attention, call `inspection::review::review(input, &request, &caps)`. It classifies the text with `review@1`, with no policy and no repairs, and gives one of five results. `Verdict::of(&result)` names each one with its exit status:

| Result | Verdict, exit | What to do |
| --- | --- | --- |
| `Ok(ReviewOutcome::Complete(review))`, no warning | `clear`, 0 | Nothing needs attention; describe the text if you like |
| `Ok(ReviewOutcome::Complete(review))`, a warning | `attention`, 1 | Show the locations in the order given, with the exact counts |
| `Ok(ReviewOutcome::InvalidEncoding(failure, ingress))` | `invalid`, 1 | Show where decoding failed |
| `Err(OperationError::InputTooLarge { .. })` | `not-evaluated`, 3 | Say the text was not read; never treat it as clear |
| Any other `Err(OperationError)` | `stopped`, 3 | Say the review could not finish; never treat it as clear |

```rust
use text_policy::inspection::review::{Medium, Outcome, Reason, ReviewOutcome, ReviewRequest, review};
use text_policy::{Edition, Options};

// A TAB, 150 zero-width spaces and a right-to-left override, from a file, showing 2 locations.
let text = format!("a\tb{}x\u{202E}y", "\u{200B}".repeat(150));
let request = ReviewRequest::new(Edition::U18, Medium::File)?.shown(2);
let ReviewOutcome::Complete(review) = review(text.as_str(), &request, &Options::for_max_input(4096))? else {
    unreachable!("valid UTF-8");
};
assert_eq!(review.outcome(), Outcome::Attention);
assert_eq!(review.warnings(), 151); // the TAB is layout, which only describes
let shown = review.locations();
assert_eq!((shown.items().len(), shown.total()), (2, 152)); // "2 of 152 locations shown"
assert_eq!(shown.items()[0].reason(), Reason::DirectionOverride);
assert_eq!(shown.items()[0].location(), 454..457); // bytes of `text`
assert_eq!(shown.items()[1].reason(), Reason::ZeroWidthSpace);
```

Each location has one primary `Reason`, which gives its class, and secondary reasons. Classes 1 to 4 warn; 5 and 6 only describe:

- **1, direction and controls**: `direction-override`, `direction-embedding`, `direction-isolate`, `direction-terminator`, `escape`, `lone-carriage-return` (a CR with no LF after it), `control` (any C0 control or DEL but TAB, LF and CR), `c1-control` (`U+0080` to `U+009F`, with Windows-1252 and code page 850 readings)
- **2, hidden content**: `tag-payload`, `variation-selectors`, `joiner` (U+200C and U+200D, and U+2060 beside a space or another invisible character), `unresolved-spelling` (a joiner or U+200B in a spelling real text uses but no source documents, such as a non-joiner after a Malayalam chillu), `byte-order-mark-in-text` (U+FEFF anywhere but at the start), `zero-width-space` (U+200B), `invisible`
- **3, deceptive spelling**: `mixed-script-word`, `direction-mark-in-word`, `styled-letter`, `blank-substitute` (U+2800), `object-placeholder` (U+FFFC)
- **4, other unusual text**: `detached-mark`, `excessive-marks`, `unassigned`, `replacement-character` (U+FFFD), `separator`, `bom-before-shebang` (a byte-order mark directly before the `#!` that starts a script)
- **5, typography, described**: `direction-mark` (U+200E, U+200F, U+061C), `typography` (compatibility characters), `emoji`, `boundary-non-joiner`, `not-nfc`, `private-use`, `space-variant`, `hyphen-variant`, `soft-hyphen`, `word-joiner` (U+2060 between two visible characters)
- **6, layout, described**: `tab`, `line-ending` (CRLF), `repeated-spaces`, `outer-whitespace`, `line-end-whitespace`, `blank-text`, `file-signature`

A match is classified in its context, so real writing passes without a warning:

- A zero-width non-joiner at a word boundary between Arabic-script letters, as Persian keyboards leave it, or after a virama at the end of a word, which Indic keyboards delete, is `boundary-non-joiner`. Beside a Latin letter it is a `joiner` warning. Non-joiners inside Persian words, joiners after a virama, Thai word-break spaces and registered emoji and variation sequences are no finding, since their rules pass them.
- A superscript or subscript number, as in m² and CO₂, a maximal run of letters with a `<super>` or `<sub>` decomposition acting as an index (following a letter, digit or closing bracket, and followed by end of token, whitespace, punctuation other than underscore `_`, or a mathematical operator, ignoring combining marks — such as `A` + U+1D40 and `x` + U+209A), a Roman numeral such as U+2167, a standalone styled letter or symbol with no letter beside it (such as ℝ, a standalone circled or parenthesized letter, or a unit square such as U+339E after a digit), and a circled, parenthesized or full-stop digit with no letter or decimal digit beside it (such as U+2460 in a paragraph tag) are `typography`. A superscript/subscript letter run inside a word (such as U+1D43 inside `paypal`), any other styled letter or symbol beside a letter (such as a bold a in "paypal" or U+2120 after a word), an enclosed or punctuated digit beside a letter or decimal digit (such as U+2488 in a host name), and every mathematical `<font>` digit are `styled-letter` warnings. An enclosed or punctuated digit (`<circle>` or `<compat>` `No`) beside a letter of Hangul, Han, Hiragana, Katakana or Bopomofo, and beside no decimal digit or letter of another script, is also `typography`, as a list marker (for example U+2462 directly before Hangul).
- Every other character that NFKC spells differently, such as the ligature U+FB02 or a spacing acute typed for a tone mark, is `typography` too: it reads the same and searches differently. The review leaves out the characters another reason covers (no-break and width spaces, the styled letters, emoji), the East Asian fullwidth and halfwidth forms, which East Asian text uses everywhere, and the compatibility characters that are a writing system's ordinary spelling: Thai SARA AM, Lao AM, HO NO and HO MO, Armenian ech-yiwn and the standalone Hangul letters. Curly quotes and dashes have no compatibility decomposition and get no note. [Generator](../tools/generate_policy.py)
- A CR with no LF after it is a `lone-carriage-return` warning: printed to a terminal it moves back to the start of the line, so the text after it covers the text before. A CRLF is only `line-ending` layout.
- C1 control characters (`U+0080` to `U+009F`) warn as `c1-control` with their Windows-1252 and code page 850 readings (`code_page_readings`), since in UTF-8 text they are usually characters from another code page read as Latin-1.
- U+2800 BRAILLE PATTERN BLANK beside Braille text is no finding; elsewhere it is a `blank-substitute`.
- The `Medium` decides a leading U+FEFF: in a `Medium::File` it is the `file-signature`, in a `Medium::String` copied from somewhere it is an `invisible` warning. Directly before `#!` it is a `bom-before-shebang` warning in either, since the system then cannot see the `#!` and does not run the script with the interpreter it names. Inside text it is a `byte-order-mark-in-text` warning: an old spelling of a word joiner or the signature of a file joined onto another, which no rule can tell apart. The one LF or CRLF that ends a file is not outer whitespace.
- A direction mark (U+200E, U+200F, U+061C) directly between two letters or digits warns as `direction-mark-in-word`: there it can reorder what right-to-left text displays, so that `photo.png` U+200F `x.exe` after an Arabic word shows as `x.exe photo.png`. At an edge of the text, or beside a space or punctuation, where names and quotations use it, it only describes as `direction-mark`.

Direction marks, U+2800, U+FFFC, controls, TAB and U+FEFF are classified from their scalar facts, whichever rule matches them, so moving a scalar between rules does not change its class. The other reasons come from the rules in `RULES`.

A location is the matches that overlap, a run of tag characters, a run of variation selectors, or a run of consecutive tabs. Line-leading ASCII space, tab, and mixed space/tab indentation followed by content on the same line is treated as layout indentation and omitted from `repeated-spaces` and `tab` locations (raw `repeated-spaces` rule match counts stay unchanged).

When a text follows one repetitive layout convention throughout, review summarizes it once in `layout_conventions` with exact counts and keeps at most `LAYOUT_DEPARTURES_KEPT` (8) contiguous 1-based inclusive departing line ranges (`start_line..=end_line`) in bounded memory on a single stream. `departures.total` counts all departing lines, and `departures.truncated` is true when the lines covered by the kept ranges are fewer than `total`. A line is a sequence of scalars terminated by LF (`U+000A`) or CRLF (`U+000D` `U+000A`), or by end of input when at least one scalar follows the last line break (`total_lines = crlf_lines + lf_lines + (column > 1)` at EOF):

- **`crlf-line-endings` (`Reason::LineEnding`):** triggered when `crlf_lines >= 5` and `crlf_lines * 5 >= (crlf_lines + lf_lines) * 4` (at least 80% of CRLF/LF line breaks). `matching_lines` is `crlf_lines`, `total_lines` is `crlf_lines + lf_lines`, and `uniform` is `lf_lines == 0`. Departures are the lines ending in bare LF (`total = lf_lines`), keeping the first 8 contiguous line ranges as `{"end_line":E,"start_line":S}`. Lone CR remains a class-1 `lone-carriage-return` warning and is never suppressed.
- **`structural-tabs` (`Reason::Tab`):** triggered when `tab_lines >= 5` and `tab_lines * 2 > total_lines` (strictly more than half of all lines carry a reported `Reason::Tab` location, excluding leading indentation). `uniform` is `tab_lines == total_lines`. Departures are lines without any reported `Reason::Tab` location (`total = total_lines - tab_lines`), keeping the first 8 contiguous line ranges as `{"end_line":E,"start_line":S}`.
- **`repeated-spaces` (`Reason::RepeatedSpaces`):** triggered when `repeated_space_lines >= 5` and `repeated_space_lines * 2 > total_lines` (strictly more than half of all lines carry a reported `Reason::RepeatedSpaces` location, excluding leading indentation). `uniform` is `repeated_space_lines == total_lines`. No departures list is kept, because lines without repeated spaces are ordinary prose or code.

Counts in `classes`, `reasons`, `rules` and `locations.total` stay exact. `locations.items()` omits only those locations whose primary reason is summarized and which carry no non-summarized secondary reason (so trailing tabs or spaces carrying `line-end-whitespace` or `outer-whitespace`, as well as all warnings and typography, remain in `locations.items()`). The JSON record includes `layout_conventions` between `ingress` and `locations`. A match that covers a word, a whitespace run, a mark sequence or the whole text becomes a secondary reason of each location it overlaps whose class is the same or higher, so it never joins two independent characters into one location. The counts by class (`class_count`) and by primary reason (`reason_counts`) count locations (so a run of tabs counts as one `tab` location, with the number of tabs in `scalars().total()`) and are exact; `rule_counts` gives each rule's raw matches, and several rules can match one location. The locations are ranked by class, then by severity within the class, then by position. `ReviewRequest::shown(n)` keeps `n` of them, 64 by default: a representative of every nonempty class first, then the first location of every nonempty reason, then the best-ranked others. The total always counts every location. `Review::in_position_order` lists the kept locations by where they start, as `text-inspect` reports them, for a reader going through the text from the top; the debugger and the browser extension keep the rank order, so their reader sees the most serious first.

A location's detail gives its extent in the input's units, its 1-based line and its column in scalars, and its first eight scalars. A tag run gives `tags()`: its decoded ASCII and the number of tag letters. A run of unexplained variation selectors gives `possible_bytes()`, a reading of the selectors as bytes, U+FE00..U+FE0F as 0 to 15 and U+E0100..U+E01EF as 16 to 255, which is a possibility, not a claim; a run of selectors that read as no byte, such as the Mongolian free variation selectors, gives none. A mixed-script word gives `word()`: the script most of its letters share and each odd letter with its script. A tag run is marked by itself, never with the visible character before it.

`write_json(out, &request, &result, ascii)` writes the one JSON form the command, the debugger and the extension read, for every verdict. It always has `classification` (`review@1`), `edition` (`id` and `digest`), `format` (`inspection-experimental-3`, the tag every inspection result carries), `medium` and `outcome`. A completed review adds `classes`, `counts`, `ingress`, `layout_conventions`, `locations` (`items`, `total`, `truncated`), `reasons` (each with its class, label and count), `rules` and `warnings`; a review that gave no result adds `error`, `limit` and, for invalid input, `location`. [`review` in review.rs](../src/inspection/review.rs) · [Tests](../tests/review.rs)

To count what a text contains instead, `inspection::inspect(input, &request, &caps)` counts what a text contains under one edition, with no policy and no repairs: its lengths, a count for each feature of the edition's vocabulary (general categories, character classes, scripts, each selected rule's matches, each pack's failures and the exemptions of `invisibles`), and one entry per distinct `Script_Extensions` value. It needs the default `anatomy` feature: without it, `InspectionRequest::new` returns `BuildError::FeatureDisabled` naming `anatomy`. Detail is kept only on request, bounded by counts, and never changes a count:

```rust
use text_policy::inspection::{
    DetailRequest, FeatureKind, FeatureSelection, InspectionOutcome, InspectionRequest, inspect,
    INSPECTION_FORMAT,
};
use text_policy::{Edition, Options, RuleId};

// Written for one format; a release that changes the format changes this tag.
assert_eq!(INSPECTION_FORMAT, "inspection-experimental-3");

let request = InspectionRequest::new(Edition::U18)?
    .features(FeatureSelection::PROPERTIES.with_rule(RuleId::INVISIBLES))
    .detail(DetailRequest::NONE.occurrences(100, 10).scalars(2));
let text = "pay\u{200C}pal"; // a zero-width non-joiner inside a Latin word
let InspectionOutcome::Complete(inspection) = inspect(text, &request, &Options::for_max_input(4096))? else {
    unreachable!("valid UTF-8");
};
let invisibles = inspection
    .features()
    .iter()
    .find(|feature| feature.kind() == FeatureKind::Rule(RuleId::INVISIBLES))
    .expect("selected");
assert_eq!(invisibles.count(), 1);
assert_eq!(inspection.occurrences().items()[0].location(), 3..6); // bytes of `text`

// Five distinct scalars, two kept: the lowest code points, `a` and `l`.
let scalars = inspection.scalars().expect("requested");
assert_eq!((scalars.items().len(), scalars.total(), scalars.is_truncated()), (2, 5, true));
assert_eq!(scalars.items()[0].scalar(), 'a');
// U+200C is not in the kept table: unknown here, not absent from the text.
```

`DetailRequest::occurrences(all, per_feature)` keeps the first occurrences by feature in vocabulary order and then by location, `characters(n)` the first characters with an inspection class in text order, and `scalars(n)` the general category, `White_Space` and `Script_Extensions` of the text's `n` lowest distinct scalars, Common, Inherited and unassigned ones included. Each list keeps its exact total and says whether it was truncated; a fact missing from a truncated list is unknown, and filling it from another Unicode table, such as a browser's, mixes editions. Input that is not valid in its encoding gives `InspectionOutcome::InvalidEncoding` with the place decoding failed. `Vocabulary::new(edition)` lists the features with their IDs and units, and its digest identifies the vocabulary. [`inspect` in inspection.rs](../src/inspection.rs) · [Inspection format](../../text-policy-ffi/README.md#the-inspection-record)

`inspection.scripts()` counts each scalar once under its whole `Script_Extensions` value: a Thai letter under Thai, the Arabic comma under the seven scripts that share it. Scalars that are only Common, Inherited or Unknown, such as ASCII digits and spaces, are not counted; a Common or Inherited scalar with its own Script_Extensions is, such as the combining acute accent under eight scripts. To name a text's scripts, name those with an entry of their own and treat a shared entry as covered when it contains a named script. Writing-system packs answer a different question: whether a policy admits the text. [`Inspection::scripts` in inspection.rs](../src/inspection.rs) · [ScriptExtensions.txt](../../bounded-unicode/tools/ucd-18.0.0/ScriptExtensions.txt)

## Why the crate builds its own Unicode tables

An NFC iterator can consume and sort a long run of non-starters (scalars with a nonzero combining class) before it yields a scalar. text-policy checks each repair's UTF-8 length before writing it, and charges scalar scratch storage to `storage_bytes`. [`ordered_decomposition_with_scratch` in mod.rs](../../bounded-unicode/src/normalization/mod.rs) · [`NonNfcRepair::push_scalar` in repairs.rs](../src/stream/repairs.rs)

Pinned Unicode, Emoji and CLDR inputs control table versions and property coverage. Both crates forbid unsafe code and have no external runtime dependencies. The gate verifies checksums, regenerates tables byte for byte and checks Unicode normalization and grapheme conformance. It compares four categories and six binary properties per scalar against ICU4X when the cache is prepared and checks selected NFC repairs against `unicode-normalization` in workspace tests. [Unicode inputs and verification](../tools/README.md) · [`nfc_lines_and_count_units` in conformance.rs](../tests/conformance.rs)
