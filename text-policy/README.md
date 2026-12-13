# Inspect and check text in Rust

Use `prose@1` for multiline body text and `label@1` for single-line titles, tags and labels. Choose from `latin@1`, `greek-limited@1`, `cyrillic-limited@1` and `cjk-limited@1`, or combine packs for multilingual fields. [Field profiles and rules](docs/policies.md)

## Use it in Rust

Add `text-policy = { path = "../integrity/text-policy" }` under `[dependencies]` and use Rust 1.95 or newer. Supply a [processing budget](docs/design.md#set-processing-budgets) with each call.

```rust
use text_policy::{Pack, Profile};

let prose = Profile::field("prose@1", Pack::Latin)?;
let result = prose.apply("Hyvää päivää!\nKuinka voit?", budget)?;
```

```rust
use text_policy::{Pack, Profile};

let label = Profile::field("label@1", Pack::Latin)?;
let result = label.apply("  Café de Paris  ", budget)?;
```

The label returns `Café de Paris`. Pass at least one pack to `Profile::field`. Call `profile.limit(unit, max)` to cap length while keeping the frozen ID. [Rust API guide](docs/design.md)

## Rules

Use `Profile::builder()` to select rules and actions for other fields. For a display name, choose the rules the field needs and leave `.allow()` unset. Use a separate identifier policy such as PRECIS or UTS #39 for account identifiers, and inspect legal name records without repairs to preserve their exact spelling. For a custom field with a pack, `.allow(Pack::Latin).repair(Rule::NonNfc)` checks the repertoire before NFC and requires the normalized output to pass. Use `text_policy::inspect` to examine original bytes, including malformed UTF-8. Findings and repairs point to the original input. [Rule vocabulary](docs/policies.md#first-principles-rules)

## Inspect a file

Run `cargo run --locked -p text-policy --bin text-inspect -- --detail copied.txt` from the repository root. Add `--field prose@1 --allow latin@1` to check a prose draft. [Inspector guide](docs/inspector.md) · [Unicode data and regeneration](tools/README.md) · [Redistribution notices](../bounded-unicode/src/normalization/LICENSES.md)

## Prior art

PRECIS defines string classes for application protocols, including an identifier class, and profiles for usernames, passwords and nicknames. The Nickname profile applies compatibility normalization (NFKC). UTS #39 specifies how to detect confusable identifiers and defines restriction levels for script mixing. text-policy checks prose and label fields against writing-system packs and rejects text or applies enumerated repairs. Its repertoire guard runs before canonical normalization (NFC) so normalization cannot admit an otherwise refused character. Findings point to original byte ranges. [RFC 8264](https://www.rfc-editor.org/rfc/rfc8264) · [RFC 8265](https://www.rfc-editor.org/rfc/rfc8265) · [RFC 8266](https://www.rfc-editor.org/rfc/rfc8266) · [UTS #39](https://www.unicode.org/reports/tr39/tr39-34.html)

See worked examples for specific platforms. [Platform presets](docs/destinations.md)

To implement or check the versioned policy contract, use the evaluation rules, document schema and test vectors. [Policy specification](spec/README.md)
