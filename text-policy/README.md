# Inspect and check text in Rust

Use `prose@1` for multiline body text and `label@1` for single-line titles, tags, labels and display names, with `Repertoire::unrestricted()` or writing-system packs (`latin@1`, `greek-limited@1`, `cyrillic-limited@1`, `cjk-limited@1`). [Field profiles and rules](docs/policies.md)

## Use it in Rust

Add `text-policy = { path = "../integrity/text-policy" }` under `[dependencies]` and use Rust 1.95 or newer. Size a [processing budget](docs/design.md#set-processing-budgets) with `Budget::for_max_input` and evaluate drafts with `Profile::evaluate_with_options`.

```rust
use text_policy::{Budget, Edition, Outcome, PackId, Profile, ReportOptions};

let budget = Budget::for_max_input(4096);
let prose = Profile::field(Edition::U18_0_2026, "prose@1", PackId::LATIN_V1)?;
let eval = prose.evaluate_with_options("Hyvää päivää!\nKuinka voit?", budget, &ReportOptions::default());
assert!(matches!(eval.outcome(), Outcome::Pass(_)));
```

```rust
use text_policy::{Budget, Edition, Outcome, PackId, Profile, ReportOptions};

let budget = Budget::for_max_input(4096);
let label = Profile::field(Edition::U18_0_2026, "label@1", PackId::LATIN_V1)?;
let eval = label.evaluate_with_options("  Café de Paris  ", budget, &ReportOptions::default());
if let Outcome::Pass(accepted) = eval.outcome() {
    assert_eq!(accepted.as_str(), "Café de Paris");
}
```

The label returns `Café de Paris`. A profile checks text with the Unicode data of the edition it names; `Edition::installed()` lists the editions a build offers and `Edition::newest()` gives the newest. Pass a `Repertoire` (`Repertoire::unrestricted()` or `Repertoire::packs(...)`) to `Profile::from_field` for `prose@1` or `label@1`, pass at least one pack to `Profile::field` for pack-restricted fields, or use `PolicyBuilder` to set length limits and custom rules. [Rust API guide](docs/design.md) · [Ingress guard demo](examples/ingress_guard_demo.rs) · [Resource profiler](examples/resource_profile.rs)

## Rules

Use `FieldId::LABEL_V1` with `Repertoire::unrestricted()` for a display name, or use `PolicyBuilder::new()` to select rules and actions for other fields. Use a separate identifier policy such as PRECIS or UTS #39 for account identifiers, and inspect legal name records without repairs to preserve their exact spelling. For a custom field with a pack, `.allow(PackId::LATIN_V1).repair(RuleId::NON_NFC_V1).compile()` checks the repertoire before NFC and requires the normalized output to pass. Use `text_policy::inspect_input` (and `text_policy::escape` for raw byte formatting) to examine original bytes without applying publication rules. Findings and repairs point to the original input. [Rule vocabulary](docs/policies.md#first-principles-rules)

## Inspect a file

Run `cargo run --locked -p text-policy --bin text-inspect -- --detail copied.txt` from the repository root. Add `--field prose@1 --unrestricted` (or `--field prose@1 --allow latin@1`) to check a prose draft. [Inspector guide](docs/inspector.md) · [Unicode data and regeneration](tools/README.md) · [Redistribution notices](../bounded-unicode/src/normalization/LICENSES.md)

## Prior art

PRECIS defines string classes for application protocols, including an identifier class, and profiles for usernames, passwords and nicknames. The Nickname profile applies compatibility normalization (NFKC). UTS #39 specifies how to detect confusable identifiers and defines restriction levels for script mixing. text-policy checks prose and label fields against writing-system packs and rejects text or applies enumerated repairs. Its repertoire guard runs before canonical normalization (NFC) so normalization cannot admit an otherwise refused character. Findings point to original byte ranges. [RFC 8264](https://www.rfc-editor.org/rfc/rfc8264) · [RFC 8265](https://www.rfc-editor.org/rfc/rfc8265) · [RFC 8266](https://www.rfc-editor.org/rfc/rfc8266) · [UTS #39](https://www.unicode.org/reports/tr39/tr39-34.html)

See adapter boundaries and ordinary limit guidance for platform integrations. [Platform limits and adapters](docs/destinations.md)

To implement or check the versioned policy contract, use the evaluation rules, document schema and test vectors. [Policy specification](spec/README.md) · [Guarantees and resource sizing](docs/guarantees.md) · [C, Python, and WebAssembly bindings](../text-policy-ffi/README.md)
