# Inspect and check text in Rust

Use `prose@1` for multiline body text and `label@1` for single-line titles, tags, labels and display names, with `Repertoire::unrestricted()` or writing-system packs (`latin@1`, `greek-limited@1`, `cyrillic-limited@1`, `cjk-limited@1`). [Field profiles and rules](docs/policies.md)

## Use it in Rust

Add `text-policy = { path = "../integrity/text-policy" }` under `[dependencies]` and use Rust 1.95 or newer. Size its [resource caps](docs/design.md#set-resource-caps) with `Options::for_max_input` from the longest input you accept and evaluate drafts with `Policy::evaluate_with_options`.

```rust
use text_policy::{Edition, Options, Outcome, PackId, PolicyBuilder, PresetId, ReportOptions, Repertoire};

let caps = Options::for_max_input(4096);
let prose = PolicyBuilder::new(Edition::U18_0_2026)
    .preset(PresetId::PROSE_V1)
    .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
    .build()?;
let eval = prose.evaluate_with_options("Hyvää päivää!\nKuinka voit?", caps, &ReportOptions::default())?;
assert!(matches!(eval.outcome(), Outcome::Pass(_)));
```

```rust
use text_policy::{Edition, Options, Outcome, PackId, PolicyBuilder, PresetId, ReportOptions, Repertoire};

let caps = Options::for_max_input(4096);
let label = PolicyBuilder::new(Edition::U18_0_2026)
    .preset(PresetId::LABEL_V1)
    .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
    .build()?;
let eval = label.evaluate_with_options("  Café de Paris  ", caps, &ReportOptions::default())?;
if let Outcome::Pass(accepted) = eval.outcome() {
    assert_eq!(accepted.as_str(), "Café de Paris");
}
```

The label returns `Café de Paris`. A policy checks text with the Unicode data of the edition it names; `Edition::installed()` lists the editions a build offers and `Edition::newest()` gives the newest. Every policy needs a repertoire, `Repertoire::unrestricted()` or `Repertoire::packs(...)`, and the builder also sets single rules, length limits and BOM handling. `policy.as_str()` gives its pinned `tp1:` string, which `Policy::parse` reads back as the same policy, so store or send that string. [Rust API guide](docs/design.md) · [Policy string](spec/policy-string-1.md) · [Ingress guard demo](examples/ingress_guard_demo.rs) · [Resource profiler](examples/resource_profile.rs)

## Rules

Use `label@1` with `Repertoire::unrestricted()` for a display name, or set rules and actions with `PolicyBuilder::action` for other fields. Use a separate identifier policy such as PRECIS or UTS #39 for account identifiers, and inspect legal name records without repairs to preserve their exact spelling. For a field with a pack, `.repertoire(Repertoire::packs(PackId::LATIN_V1.into())).action(RuleId::NON_NFC_V1, Action::Repair).build()` checks the repertoire before NFC and requires the normalized output to pass. Use `text_policy::inspect_input` (and `text_policy::escape` for raw byte formatting) to examine original bytes without applying publication rules. Findings and repairs point to the original input. [Rule vocabulary](docs/policies.md#first-principles-rules)

## Inspect a file

Run `cargo run --locked -p text-policy --bin text-inspect -- --detail copied.txt` from the repository root. Add `--field prose@1 --unrestricted` (or `--field prose@1 --allow latin@1`) to check a prose draft. [Inspector guide](docs/inspector.md) · [Unicode data and regeneration](tools/README.md) · [Redistribution notices](../bounded-unicode/src/normalization/LICENSES.md)

## Prior art

PRECIS defines string classes for application protocols, including an identifier class, and profiles for usernames, passwords and nicknames. The Nickname profile applies compatibility normalization (NFKC). UTS #39 specifies how to detect confusable identifiers and defines restriction levels for script mixing. text-policy checks prose and label fields against writing-system packs and rejects text or applies enumerated repairs. Its repertoire guard runs before canonical normalization (NFC) so normalization cannot admit an otherwise refused character. Findings point to original byte ranges. [RFC 8264](https://www.rfc-editor.org/rfc/rfc8264) · [RFC 8265](https://www.rfc-editor.org/rfc/rfc8265) · [RFC 8266](https://www.rfc-editor.org/rfc/rfc8266) · [UTS #39](https://www.unicode.org/reports/tr39/tr39-34.html)

See adapter boundaries and ordinary limit guidance for platform integrations. [Platform limits and adapters](docs/destinations.md)

To implement or check the versioned policy contract, use the evaluation rules, document schema and test vectors. [Policy specification](spec/README.md) · [Guarantees and resource sizing](docs/guarantees.md) · [C, Python, and WebAssembly bindings](../text-policy-ffi/README.md)
