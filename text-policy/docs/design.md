# Apply a text profile and read its result

Keep the original bytes if you need to show what the author typed or explain a refusal. Build a `Policy` or parse its pinned string, size its caps with `Options::for_max_input` from your maximum accepted input length, and call `admit`. [Rust quick start](../README.md#use-it-in-rust) · [Field profiles and rules](policies.md) · [Guarantees and sizing](guarantees.md) · [Ingress guard demo](../examples/ingress_guard_demo.rs) · [Resource profiler](../examples/resource_profile.rs)

```rust
use text_policy::{
    Admission, Edition, LimitBounds, Options, PackId, PolicyBuilder, PresetId, Repertoire, Unit,
};

let policy = PolicyBuilder::new(Edition::U18_0_2026)
    .preset(PresetId::PROSE_V1)
    .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
    .limit(Unit::Bytes, LimitBounds { min: None, max: Some(4096) })
    .build()?;
let caps = Options::for_max_input(4096);
match policy.admit(draft, &caps) {
    Ok(Admission::Pass(accepted)) => use_text(accepted.as_str()),
    Ok(Admission::Refuse(refused)) => show_violations(refused.violations(), refused.total()),
    Err(error) => withhold(error),
}
```

Admission stops at the first stage that fails and reports every violation there. The stages are strict decoding (optionally stripping a leading byte-order mark), each selected repair before normalization, the candidate those repairs leave, and the output after canonical normalization (NFC) if selected, which also has to satisfy the repairs and the length limits. Admission never repairs or normalizes a refused text to look for more violations. An input over its cap, or an admission that needs more output or storage than its caps, gives an `OperationError` and no result; the detail a refusal keeps never does. [`Policy::admit` in policy.rs](../src/policy.rs) · [admission.rs](../src/admission.rs) · [Refusals](../spec/core-1.md#refusals) · [Repair order and match boundaries](policies.md#first-principles-rules)

A preset fills the rule map, and each later `action` replaces one rule's action; `Action::Permit` removes the rule. `build` requires a repertoire. `policy.into_builder()` gives a builder holding the policy's edition, rules, repertoire, limits and BOM mode, from which to derive a changed policy. `policy.as_str()` is the policy's pinned `tp1:` string: store or send it, and read it back with `Policy::parse`, which accepts only that exact spelling. Two policies are equal when their strings are. `policy.preset()` names the preset whose rule map the policy has exactly, if any, which is how the inspector and debugger label it. [Field profiles](policies.md#field-profiles) · [Policy string](../spec/policy-string-1.md)

## Use the output

`Admission::Pass(accepted)` gives the accepted text. `accepted.as_str()` and `accepted.into_cow()` borrow the input when the UTF-8 spelling stayed unchanged and own repaired or transcoded text otherwise. `accepted.counts()` gives its lengths, `accepted.ingress()` the input's encoding and any consumed byte-order mark, and `accepted.repairs()` the coalesced `RepairLedger`. Each `RepairRecord` names its rule, the range it replaced in that pass's input, the replacement, its attribution to the original input and, when one survives, its span in the accepted output. Replaying the records over the decoded input reproduces the accepted output. NFC can expand a spelling, for example U+0958 grows from three UTF-8 bytes to six. [`RepairRecord` in ledger.rs](../src/ledger.rs) · [Repair replay](../spec/core-1.md#repair-replay) · [Canonical normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

`Admission::Refuse(refused)` gives the violations of the stage that failed, `refused.at()`. `refused.violations()` lists the first 64 (`WITNESSES`) in source order. Each has its `CheckPoint`, its `Reason` and its `Location` in the original input. The reason is a rule with what it matched, a character outside the repertoire, a repair that cannot be applied, a length limit with its bound and the actual count, or an encoding error. `refused.total()` counts every violation, `refused.is_truncated()` says whether some were not kept, and `refused.count(subject)` gives the exact count for one rule, the repertoire, a limit unit and direction, or the encoding. The first violation is the earliest problem in the text, so show it first. `Options::with_diagnostic(true)` keeps the refused text at the failing stage as `refused.diagnostic()`; one longer than the output cap is left out. [`Refused` in admission.rs](../src/admission.rs)

## Keep annotation ranges and cap a request

text-policy does not move caller ranges, such as mentions or links, through its repairs. The ledger lists every edit in repair order with the range it replaced in that pass's input and its replacement, so annotation ranges can be carried through the repairs outside the library. Admit each field of a multi-field request with its own call, and keep any limit on the whole request in your own code. The ingress guard demo runs five common traps through one profile. [Ingress guard demo](../examples/ingress_guard_demo.rs)

## Locate a violation

In `"é\u{202E}x"`, RIGHT-TO-LEFT OVERRIDE spans `2..5` because `é` takes the first two UTF-8 bytes. Violation locations and repair attributions point back to the original input with zero-based, exclusive-end byte ranges, or UTF-16 code units when `Input::utf16_units` is supplied. A location is one exact span, two or more disjoint exact spans, a conservative covering span, or the whole field for a length limit. One of more than 16 disjoint spans (`MAX_LOCATION_SPANS`) is given as its covering span. For lossless raw-byte diagnostics, `escape` formats original bytes using `\u{202E}` for non-ASCII/non-printing scalars and `\xFF` for malformed bytes. [`Location` in location.rs](../src/location.rs) · [`escape` in lib.rs](../src/lib.rs)

## Inspect a text

`inspection::inspect(input, &request, &caps)` counts what a text contains under one edition, with no policy and no repairs. It gives the text's lengths, a count for each feature of the edition's vocabulary, and one entry per distinct `Script_Extensions` value. The features are general categories, character classes, scripts and script extensions, each rule's matches, each pack's failures and the exemptions of `invisibles@1`. An `InspectionRequest` names the edition, the features to count (`FeatureSelection`) and the detail to keep (`DetailRequest`): occurrences with their locations and match kinds, characters with their classes, and under each `Script_Extensions` value the distinct characters that have it. Counts never depend on the detail kept, and detail over its bound is marked truncated. `inspect` returns `InspectionOutcome::{Complete, InvalidEncoding}` or an `OperationError`, and needs the `anatomy` feature. `Vocabulary::new(edition)` lists the features with their IDs and the digest of the vocabulary. [`inspect` in inspection.rs](../src/inspection.rs)

## List the scripts a text uses

`inspection.scripts()` counts the writing systems a text uses, from that edition's `Script_Extensions` data. Script codes and names come from the same edition. Each scalar counts once, under its whole value: a Thai letter under Thai, the Arabic comma under the seven scripts that share it. Common, Inherited and Unknown scalars, such as ASCII digits, spaces and unassigned code points, are not counted. To name a text's scripts, name those with an entry of their own and treat a shared entry as covered when it contains a named script. Writing-system packs answer a different question: whether a policy admits the text. [`Inspection::scripts` in inspection.rs](../src/inspection.rs) · [ScriptExtensions.txt](../../bounded-unicode/tools/ucd-18.0.0/ScriptExtensions.txt)

## Choose a count

`inspection.counts()` gives a text's lengths without applying publication rules; request `FeatureSelection::PROPERTIES` and no detail when you need only those. `accepted.counts()` gives the lengths of accepted text. Match the unit to the receiver's field. Grapheme clusters follow the edition's Unicode version.

The example in the table is the woman scientist emoji: WOMAN (U+1F469) and MICROSCOPE (U+1F52C) joined by ZERO WIDTH JOINER (U+200D). Each emoji takes four UTF-8 bytes and two UTF-16 units, and the joiner takes three bytes and one unit.

| `Unit` | What it counts | `👩\u{200D}🔬` |
| --- | --- | ---: |
| `Bytes` | UTF-8 bytes | 11 |
| `Scalars` | Unicode code points representable as a Rust `char` | 3 |
| `Utf16Units` | 16-bit pieces of a UTF-16 encoding | 5 |
| `Graphemes` | Extended grapheme clusters, such as a base letter plus its accents | 1 |

A length limit refuses with `Reason::Limit { unit, direction, bound, actual }` for every bound the output violates, including a maximum and a minimum violated at once. [Default grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)


## Set resource caps

Size caps with `Options::for_max_input(max_input_bytes)` from the largest input your caller accepts; never pass an untrusted input's own length. Adjust one cap with `with_input_bytes`, `with_output_bytes` or `with_storage_bytes`. A cap is not part of a policy: the same policy gives the same result under any caps that let the call finish, except that a refused candidate longer than the output cap is left out. Treat any `OperationError` as a decision to withhold publication. [Resource sizing guidance](guarantees.md#resource-sizing-guidance) · [Resource profiler](../examples/resource_profile.rs)

| Cap | What it bounds | On too little |
| --- | --- | --- |
| `input_bytes` | Supplied bytes, two per native UTF-16 code unit, checked before anything is decoded or copied | `OperationError::InputTooLarge`, input not decoded |
| `output_bytes` | The UTF-8 length of each text the call produces: the accepted text, the decoded text of a UTF-16 input and each repaired text | `OperationError::Capacity` naming output |
| `storage_bytes` | Mandatory working storage held at once, checked before each allocation | `OperationError::Capacity` naming storage |

A failed allocation gives `OperationError::AllocationFailed`. Retained detail is bounded by counts, not by these caps: a refusal keeps its first 64 violations, and an `InspectionRequest` bounds the occurrences and characters an inspection keeps. A diagnostic refused text longer than the output cap is left out.

## Why the crate builds its own Unicode tables

An NFC iterator can consume and sort a long run of non-starters (scalars with a nonzero combining class) before yielding a scalar. text-policy checks each repair’s UTF-8 length before writing it. Scalar scratch storage falls outside `output_bytes` and is bounded under `storage_bytes`. [`ordered_decomposition_with_scratch` in mod.rs](../../bounded-unicode/src/normalization/mod.rs) · [`replace` in rewrite.rs](../src/profile/rewrite.rs)

Pinned Unicode, Emoji and CLDR inputs control table versions and property coverage. Both crates forbid unsafe code and have no external runtime dependencies. The gate verifies checksums, regenerates tables byte for byte and checks Unicode normalization and grapheme conformance. It compares four categories and six binary properties per scalar against ICU4X when the cache is prepared and checks selected NFC repairs against `unicode-normalization` in workspace tests. [Unicode inputs and verification](../tools/README.md) · [`nfc_lines_and_count_units` in conformance.rs](../tests/conformance.rs)
