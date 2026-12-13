# Inspect and check text in Rust

Use `prose@1` for multiline body text and `label@1` for single-line names and titles. Choose from `latin@1`, `greek-limited@1`, `cyrillic-limited@1` and `cjk-limited@1`, or combine packs for multilingual fields. Submit `result.output` only on `Verdict::Pass`. [Field profiles and packs](docs/policies.md#field-profiles)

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

Use `Profile::builder()` to select rules and actions for other fields. For example, `.allow(Pack::Latin).repair(Rule::NonNfc)` checks the repertoire before NFC and requires the normalized output to pass. Use `text_policy::inspect` to examine original bytes, including malformed UTF-8. Findings and repairs point to the original input. [Rule vocabulary](docs/policies.md#first-principles-rules)

## Destination presets

Use `Profile::named("bluesky-post@2026-12")` or another dated preset for a publishing destination's own limits and checks. Call `into_builder()` to add rules or a repertoire. [Preset table](docs/policies.md#destination-presets)

## Inspect a file

Run `cargo run --locked -p text-policy --bin text-inspect -- --detail copied.txt` from the repository root. Add `--field prose@1 --allow latin@1` to check a prose draft. [Inspector guide](docs/inspector.md) · [Unicode data and regeneration](tools/README.md) · [Redistribution notices](../bounded-unicode/src/normalization/LICENSES.md)

## Prior art

PRECIS defines string classes for application protocols, including an identifier class, and profiles for usernames, passwords and nicknames. The Nickname profile applies compatibility normalization (NFKC). UTS #39 specifies how to detect confusable identifiers and defines restriction levels for script mixing. text-policy checks prose and label fields against writing-system packs and rejects text or applies enumerated repairs. Its repertoire guard runs before canonical normalization (NFC) so normalization cannot admit an otherwise refused character. Findings point to original byte ranges. [RFC 8264](https://www.rfc-editor.org/rfc/rfc8264) · [RFC 8265](https://www.rfc-editor.org/rfc/rfc8265) · [RFC 8266](https://www.rfc-editor.org/rfc/rfc8266) · [UTS #39](https://www.unicode.org/reports/tr39/tr39-34.html)
