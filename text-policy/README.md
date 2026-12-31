# Check text before you trust it

Almost no text is unconstrained, so we can constrain it: every field ends up somewhere, and where it ends up decides which characters belong in it and which hide, mislead or break what reads them. Give each field a policy (a preset, a writing-system repertoire and the field's limits, pinned as a `tp1:` string), and admit, repair or refuse its text the same way in every language and layer.

To check files, run the command-line inspector, `text-inspect`: `text-inspect FILE...` says what deserves attention in each file, and `text-inspect --policy source FILE...` refuses direction controls, hidden characters and terminal controls in source code, with `PATH:LINE:COL` lines for the places kept (up to 64 violations per file, adjacent identical places grouped). To check a text field in an application, give the field a policy built from a preset, a repertoire and the field's limits, store the policy's pinned `tp1:` string, and publish only the text that `Policy::admit` accepts. [Inspector guide](docs/inspector.md) · [Configurations for common destinations](docs/destinations.md)

## Check files from the command line

Build the inspector once from the root of a checkout, with Rust 1.95 or newer, then run it:

```sh
cargo build --release --locked -p text-policy --bin text-inspect
target/release/text-inspect copied.txt
target/release/text-inspect --policy prose --allow latin-text notes.txt
set -o pipefail
git ls-files -z | target/release/text-inspect --policy source --skip-binary --files-from - --null --format github
```

The first line lists unusual characters with their line and column, the second checks a file as a multiline prose field restricted to Latin text, and the last two check every tracked file in CI, one GitHub annotation per finding, and fail when `git ls-files` does. Exit status 0 means every checked file passed (entries skipped by `--skip-binary` or `--changed-lines` are reported as not checked), 1 that a check found something, 2 a usage or read error, 3 a check stopped by a cap and 4 an edition this build lacks. `-o clean.txt` writes the accepted text of a policy check, with the policy's repairs, to a new file; `text-inspect clean --policy prose draft.txt` previews those repairs, and `text-inspect clean --policy prose --remove U+0003 draft.txt` previews removing a character the policy refuses, before anything is written. A scalar is one Unicode code point other than a surrogate; a grapheme cluster is what a reader sees as one character (such as a letter with its accent or a flag). [Inspector guide](docs/inspector.md#terms) · [Cleaning](docs/cleaning.md) · [Recipes](docs/recipes.md)

## Use it in Rust

Add `text-policy = { path = "../integrity/text-policy" }` under `[dependencies]` and use Rust 1.95 or newer. This configures a required display name, stores its policy, reloads it and checks one value, in a function that returns `Result<(), Box<dyn std::error::Error>>`:

```rust
use text_policy::{
    Admission, Edition, LimitBounds, Options, Policy, PolicyBuilder, PresetId, Unit,
};

// Configure the field: a preset and the field's own limits, in any writing system.
let display_name = PolicyBuilder::new(Edition::U18)
    .preset(PresetId::LABEL)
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

The stored string begins `tp1:u18.0r1:any:` and ends in a checksum. It names the Unicode edition, the action of every rule it uses, the repertoire and the limits. Every build that installs that edition and the definitions the string names reads it back as the same policy, and a build that does not install it refuses it rather than substitute another. `Policy::parse` accepts only that exact spelling. Store the string, never the preset name or a short form such as `label:any`: those name no edition, so whatever expands them chooses one (`Policy::parse_or_expand` takes it as an argument; the inspector and debugger links take the newest installed), and after an edition upgrade they can name a different policy. [Presets and pinned strings](docs/policies.md#build-a-policy-and-pin-it) · [Policy string](spec/policy-string-1.md)

The limits are part of the policy, so `"   "` is refused: once trimmed, it has no grapheme cluster. The caps are not: an input longer than 1,024 bytes returns `OperationError::InputTooLarge` without being read. Size the caps from the longest input the field takes, never from the input at hand. [Rust API guide](docs/design.md) · [Resource limits](docs/guarantees.md#enforced-limits)

## Use it in a validation library

Applications validate fields with Zod, Pydantic, serde or a form library, so give each text field its pinned policy there: the value your code receives is then the accepted text, repairs applied, and a refusal arrives as that library's own error, one per problem, with its line, column and byte range. The adapters add no dependency to text-policy and take only pinned strings. [Use it in a validation library](docs/recipes.md#use-it-in-a-validation-library)

- **JavaScript.** `tp.standardSchema(pinned, { maxInput })` is a Standard Schema, which TanStack Form takes as it is; Zod and Valibot take it inside an object through `zodTransform` and `valibotTransform`, and Hono's validator through either. [JavaScript](docs/recipes.md#javascript-zod-valibot-tanstack-form-and-hono)
- **Python.** `Annotated[str, tp.TextPolicy(pinned, max_input=N)]` in a Pydantic model or a FastAPI body; called directly in a Django form's `clean_<field>`. [Python](docs/recipes.md#python-pydantic-fastapi-and-django)
- **Rust.** `text_policy::field::Field`, with a serde newtype to copy, for serde_json or any framework that deserializes with serde. [Rust](docs/recipes.md#rust-serde)

## What is stable

- **Admission is stable.** Editions, `PolicyBuilder`, `Policy::parse` and `Policy::admit`, `Options`, `Input`, and everything an admission returns: `Accepted`, `Refused`, the repair ledger and the locations. These are the first release's compatibility promise. The C library's admission interface, ABI version 1.0, offers the same operations to C, Python and JavaScript. [Operations by tier](docs/guarantees.md#stability-tiers) · [C, Python and WebAssembly](../text-policy-ffi/README.md)
- **Findings, inspection, review, cleaning and the one-call check are experimental.** Any release can change a refusal's findings (`Refused::findings`), inspection (`text_policy::inspection`), review (`inspection::review`), transforms and cleaning (`transform`) with their net changes (`changes`), the one-call check (`check` and `Policy::check`), and descriptions and scalar labels (`describe`). The same holds for these calls in the bindings: Python's `inspect`, `review`, `transform`, `scalar_labels` and a policy's `check` and `clean`, and JavaScript's `inspect`, `review`, `transform`, `scalarLabels` and a policy's `check` and `clean`. Inspection counts what a text contains, with no policy; its vocabulary, counting rules and result shape are versioned together by the format tag `inspection-experimental-3` (`INSPECTION_FORMAT`), so check it before reading a result. [Operations by tier](docs/guarantees.md#stability-tiers) · [Inspect a text](docs/design.md#inspect-a-text-experimental)
- **Integrations carry no promise.** `Edition::unicode()` hands out the bounded-unicode tables that the inspector's `anatomy` and the debugger read, the Cargo feature `unstable-retained-heap` adds `Admission::retained_heap_bytes` for the debugger's retention budget, and `escape` writes the inspector's escaped notation. They follow this release's internals.

## Choose a field profile

Use `prose` for multiline body text and `label` for single-line titles, labels and display names, in any writing system or restricted to writing-system packs (`latin-text`, `greek-text`, `cyrillic-text`, `east-asian-text`). text-policy checks text that people read. For account identifiers, check the application's own grammar, as the policy guide's example does, and compare names with the confusable detection of UTS #39. PRECIS (RFC 8264), the IETF framework for usernames, is practically dead; text-policy keeps its ideas. [PRECIS and UTS #39](docs/evidence/standards/parity.md) · [Field profiles and rules](docs/policies.md) · [Account names and identifiers](docs/policies.md#account-names-and-identifiers) · [UTS #39](https://www.unicode.org/reports/tr39/tr39-34.html)

To implement the policy string or check results independently, use the specification and its vectors. [Policy specification](spec/README.md) · [Unicode data and regeneration](tools/README.md) · [Redistribution notices](../bounded-unicode/src/normalization/LICENSES.md)
