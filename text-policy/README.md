# Check text fields in Rust

Give each text field a policy built from a preset, a repertoire and the field's limits, store the policy's pinned `tp1:` string, and publish only the text that `Policy::admit` accepts. A refusal or an `OperationError` means nothing is published. [Configurations for common destinations](docs/destinations.md)

## Use it in Rust

Add `text-policy = { path = "../integrity/text-policy" }` under `[dependencies]` and use Rust 1.95 or newer. This configures a required display name, stores its policy, reloads it and checks one value, in a function that returns `Result<(), Box<dyn std::error::Error>>`:

```rust
use text_policy::{
    Admission, Edition, LimitBounds, Options, Policy, PolicyBuilder, PresetId, Repertoire, Unit,
};

// Configure the field: a preset, a repertoire and the field's own limits.
let display_name = PolicyBuilder::new(Edition::U18_0_2026)
    .preset(PresetId::LABEL_V1)
    .repertoire(Repertoire::unrestricted())
    .limit(Unit::Graphemes, LimitBounds { min: Some(1), max: None })
    .limit(Unit::Bytes, LimitBounds { min: None, max: Some(256) })
    .build()?;

// Store the pinned string; it is the whole policy.
let stored: String = display_name.as_str().to_owned();

// Wherever the field is checked, reload exactly that policy.
let policy = Policy::parse(&stored)?;
let caps = Options::for_max_input(1024); // the longest input this field takes

match policy.admit("\u{00A0}Ada\u{00A0}Lovelace  ", &caps)? {
    Admission::Pass(accepted) => {
        // Publish only the accepted text.
        assert_eq!(accepted.as_str(), "Ada Lovelace");
    }
    Admission::Refuse(refused) => {
        // Publish nothing; tell the author what to change.
        for violation in refused.violations() {
            eprintln!("{:?}: {}", violation.location(), violation.reason().describe(policy.edition()));
        }
    }
}
```

The stored string begins `tp1:u18.0.0-e18.0-cldr49-r1:any:` and ends in a checksum. It names the Unicode edition, the action of every rule it uses, the repertoire and the limits. Every build that installs that edition and the definitions the string names reads it back as the same policy, and a build that does not install it refuses it rather than substitute another. `Policy::parse` accepts only that exact spelling. Store the string, never the preset name or a short form such as `label@1:any`: those name no edition, so whatever expands them chooses one (`Policy::parse_or_expand` takes it as an argument; the inspector and debugger links take the newest installed), and after an edition upgrade they can name a different policy. [Presets and pinned strings](docs/policies.md#build-a-policy-and-pin-it) · [Policy string](spec/policy-string-1.md)

The limits are part of the policy, so `"   "` is refused: once trimmed, it has no grapheme cluster. The caps are not: an input longer than 1,024 bytes returns `OperationError::InputTooLarge` without being read. Size the caps from the longest input the field takes, never from the input at hand. [Rust API guide](docs/design.md) · [Resource limits](docs/guarantees.md#enforced-limits)

## What is stable

- **Admission is stable.** Editions, `PolicyBuilder`, `Policy::parse` and `Policy::admit`, `Options`, `Input`, and everything an admission returns: `Accepted`, `Refused`, the repair ledger and the locations. These are the first release's compatibility promise. The C library's admission interface, ABI version 4, offers the same operations to C, Python and JavaScript. [Operations by tier](docs/guarantees.md#stability-tiers) · [C, Python and WebAssembly](../text-policy-ffi/README.md)
- **Inspection is experimental.** `text_policy::inspection` counts what a text contains, with no policy. Its vocabulary, counting rules and result shape are versioned together by the format tag `inspection-experimental-2` (`INSPECTION_FORMAT`), which can change in any release; check it before reading a result. [Inspect a text](docs/design.md#inspect-a-text-experimental)
- **Integrations carry no promise.** `Edition::unicode()` hands out the bounded-unicode tables that the inspector's `anatomy` and the debugger read, the Cargo feature `unstable-retained-heap` adds `Admission::retained_heap_bytes` for the debugger's retention budget, and `escape` writes the inspector's escaped notation. They follow this release's internals.

## Check a file from the command line

The inspector, `text-inspect`, is built from the source repository. Run `cargo run --locked -p text-policy --bin text-inspect -- --detail copied.txt` from the root of a checkout to list unusual characters with their byte ranges. Add `--field prose@1 --unrestricted` to check the file as a prose field, or run `cargo run --locked -p text-policy --bin text-inspect -- --print-policy-string --policy-string prose@1:any` to get a configuration's pinned string. [Inspector guide](docs/inspector.md)

## Choose a field profile

Use `prose@1` for multiline body text and `label@1` for single-line titles, labels and display names, with `Repertoire::unrestricted()` or writing-system packs (`latin@1`, `greek-limited@1`, `cyrillic-limited@1`, `cjk-limited@1`). text-policy checks text that people read. For account identifiers, use an identifier profile such as PRECIS (RFC 8264, with the username and nickname profiles of RFC 8265 and RFC 8266) or the confusable detection of UTS #39. [Field profiles and rules](docs/policies.md) · [RFC 8264](https://www.rfc-editor.org/rfc/rfc8264) · [RFC 8265](https://www.rfc-editor.org/rfc/rfc8265) · [RFC 8266](https://www.rfc-editor.org/rfc/rfc8266) · [UTS #39](https://www.unicode.org/reports/tr39/tr39-34.html)

To implement the policy string or check results independently, use the specification and its vectors. [Policy specification](spec/README.md) · [Unicode data and regeneration](tools/README.md) · [Redistribution notices](../bounded-unicode/src/normalization/LICENSES.md)
