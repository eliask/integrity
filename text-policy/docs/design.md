# Apply a text profile and read its result

Keep the original bytes if you need to show what the author typed or explain a refusal. Build a `Policy` or parse its pinned string, size its caps with `Options::for_max_input` from your maximum accepted input length, and call `evaluate_with_options`. [Rust quick start](../README.md#use-it-in-rust) · [Field profiles and rules](policies.md) · [Guarantees and sizing](guarantees.md) · [Ingress guard demo](../examples/ingress_guard_demo.rs) · [Resource profiler](../examples/resource_profile.rs)

```rust
use text_policy::{
    Edition, LimitBounds, Options, Outcome, PackId, PolicyBuilder, PresetId, ReportOptions,
    Repertoire, Unit,
};

let policy = PolicyBuilder::new(Edition::U18_0_2026)
    .preset(PresetId::PROSE_V1)
    .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
    .limit(Unit::Bytes, LimitBounds { min: None, max: Some(4096) })
    .build()?;
let caps = Options::for_max_input(4096);
match policy.evaluate_with_options(draft, caps, &ReportOptions::default()) {
    Ok(eval) => match eval.outcome() {
        Outcome::Pass(accepted) => use_text(accepted.as_str()),
        Outcome::Refuse(refused) => show_refusal(refused.deciding_refusal(), refused.attribution()),
    },
    Err(error) => withhold(error),
}
```

Evaluation stops at the first stage that fails, and the refusal names one rule or limit that failed there. `evaluate_with_options` decodes ingress bytes (optionally stripping a leading byte-order mark when configured), runs selected pre-normalization repairs, and checks rejected rules before applying canonical normalization (NFC) if selected. It then re-checks the normalized candidate and applies length limits. An input over its cap, or an evaluation that needs more output or storage than its caps, gives an `OperationError` and no result; optional report sections never do. A section that finds more entries than `ReportOptions` lets it keep is `SectionState::Truncated` and counts the rest in `omitted_findings` or `omitted_observations`; only `SectionState::Complete` lists everything. [`Policy::evaluate_with_options` in policy.rs](../src/policy.rs) · [`run_core_with_modes` in evaluation.rs](../src/evaluation.rs) · [Repair order and match boundaries](policies.md#first-principles-rules)

A preset fills the rule map, and each later `action` replaces one rule's action; `Action::Permit` removes the rule. `build` requires a repertoire. `policy.into_builder()` gives a builder holding the policy's edition, rules, repertoire, limits and BOM mode, from which to derive a changed policy. `policy.as_str()` is the policy's pinned `tp1:` string: store or send it, and read it back with `Policy::parse`, which accepts only that exact spelling. Two policies are equal when their strings are. `policy.preset()` names the preset whose rule map the policy has exactly, if any, which is how the inspector and debugger label it. [Field profiles](policies.md#field-profiles) · [Policy string](../spec/policy-string-1.md)

## Use the output

`Outcome::Pass(accepted)` provides an `Accepted` value that records the edition it was checked under. `accepted.as_str()` and `accepted.into_cow()` borrow the input when the UTF-8 spelling stayed unchanged and own repaired or transcoded text otherwise. `accepted.ledger()` holds a coalesced `RepairLedger`. Each `RepairRecord` names its rule, the range it replaced in that pass's input, the replacement, its attribution to the original input and, when one survives, its span in the accepted output. Replaying the records over the decoded input reproduces the accepted output. NFC can expand a spelling, for example U+0958 grows from three UTF-8 bytes to six. [`RepairRecord` in ledger.rs](../src/ledger.rs) · [Repair replay](../spec/core-1.md#repair-replay) · [Canonical normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

`Outcome::Refuse(refused)` carries `refused.deciding_refusal()` (the `(class, target, source)` tuple), `refused.reason()`, and `refused.attribution()` pointing back to the original input coordinates. Enable `ReportOptions::new().refused_candidate(true)` when you need `refused.diagnostic_candidate()` for diagnostics; a candidate longer than the output cap is left out. [`Refused` in evaluation.rs](../src/evaluation.rs)

## Keep annotation ranges and cap a request

text-policy does not move caller ranges, such as mentions or links, through its repairs. The ledger lists every edit in repair order with the range it replaced in that pass's input and its replacement, so annotation ranges can be carried through the repairs outside the library. Evaluate each field of a multi-field request with its own call, and keep any limit on the whole request in your own code. The ingress guard demo runs five common traps through one profile. [Ingress guard demo](../examples/ingress_guard_demo.rs)

## Locate a finding

In `"é\u{202E}x"`, RIGHT-TO-LEFT OVERRIDE spans `2..5` because `é` takes the first two UTF-8 bytes. `PolicyFinding` and `Refused::attribution()` point back to the original input (`Attribution::{Exact, Disjoint, Covering, Inserted, Unavailable}`) using zero-based, exclusive-end byte ranges (or UTF-16 code units when `Input::utf16_units` is supplied). Enable `ReportOptions::new().observations(cap)` to collect neutral `TextObservation` entries alongside policy findings.

Use `inspect_input(edition, input, caps, report)` to decode and examine source bytes under one `Edition` independently of publication rules, returning `MeasureOutcome::{Complete, InvalidEncoding}` or an `OperationError`. For lossless raw-byte diagnostics, `escape` formats original bytes using `\u{202E}` for non-ASCII/non-printing scalars and `\xFF` for malformed bytes. [`inspect_input` in evaluation.rs](../src/evaluation.rs) · [`escape` in lib.rs](../src/lib.rs)

## List the scripts a text uses

Call `scripts_present(edition, input, caps)` to count the writing systems a text uses, from that edition's `Script_Extensions` data. Script codes and names come from the same edition. Each scalar counts once, under its whole value: a Thai letter under Thai, the Arabic comma under the seven scripts that share it. Common, Inherited and Unknown scalars, such as ASCII digits, spaces and unassigned code points, are not counted. To name a text's scripts, name those with an entry of their own and treat a shared entry as covered when it contains a named script. The call needs the `anatomy` feature and keeps to its caps like `inspect_input`. Writing-system packs answer a different question: whether a policy admits the text. [`scripts_present` in scripts.rs](../src/scripts.rs) · [ScriptExtensions.txt](../../bounded-unicode/tools/ucd-18.0.0/ScriptExtensions.txt)

## Choose a count

Use `measure_input(edition, input, caps)` when you only need length counts without applying publication rules. Match the unit to the receiver's field. Both `measure_input` and `inspect_input` report the `Edition` they were given, which identifies the Unicode version used to count grapheme clusters. [`measure_input` in evaluation.rs](../src/evaluation.rs)

The example in the table is the woman scientist emoji: WOMAN (U+1F469) and MICROSCOPE (U+1F52C) joined by ZERO WIDTH JOINER (U+200D). Each emoji takes four UTF-8 bytes and two UTF-16 units, and the joiner takes three bytes and one unit.

| `Unit` | What it counts | `👩\u{200D}🔬` |
| --- | --- | ---: |
| `Bytes` | UTF-8 bytes | 11 |
| `Scalars` | Unicode code points representable as a Rust `char` | 3 |
| `Utf16Units` | 16-bit pieces of a UTF-16 encoding | 5 |
| `Graphemes` | Extended grapheme clusters, such as a base letter plus its accents | 1 |

A limit refusal returns `RefusalReason::MaxLimitExceeded(MaxLimitViolation)` or `RefusalReason::MinLimitNotMet(MinLimitViolation)` and populates `Report::limits()` with per-unit `LimitReport` entries. On a maximum failure, `fit_boundary()` returns `FitBoundary::FitsThrough(offset)` for a non-empty prefix that fits the limit at a grapheme boundary (for `Unit::Graphemes`) or a scalar boundary (otherwise), `FitBoundary::NoFit` when even the first unit exceeds the cap, or `FitBoundary::Unavailable` when no boundary applies, such as for a unit without a maximum. Check any cut prefix again before submission. [Default grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)

## Set resource caps

Size caps with `Options::for_max_input(max_input_bytes)` from the largest input your caller accepts; never pass an untrusted input's own length. Adjust one cap with `with_input_bytes`, `with_output_bytes` or `with_storage_bytes`. A cap is not part of a policy: the same policy gives the same result under any caps that let the call finish, except that a refused candidate longer than the output cap is left out. Treat any `OperationError` as a decision to withhold publication. [Resource sizing guidance](guarantees.md#resource-sizing-guidance) · [Resource profiler](../examples/resource_profile.rs)

| Cap | What it bounds | On too little |
| --- | --- | --- |
| `input_bytes` | Supplied bytes, two per native UTF-16 code unit, checked before anything is decoded or copied | `OperationError::InputTooLarge`, input not evaluated |
| `output_bytes` | The UTF-8 length of each text the call produces: the accepted text, the decoded text of a UTF-16 input and each repaired text | `OperationError::Capacity` naming output |
| `storage_bytes` | Mandatory working storage held at once, checked before each allocation | `OperationError::Capacity` naming storage |

A failed allocation gives `OperationError::AllocationFailed`. Retained detail is bounded by counts, not by these caps: a refusal keeps its first 64 violations, `ReportOptions` bounds findings and observations, and an `InspectionRequest` bounds the occurrences and characters an inspection keeps. A refused text longer than the output cap is left out.

## Why the crate builds its own Unicode tables

An NFC iterator can consume and sort a long run of non-starters (scalars with a nonzero combining class) before yielding a scalar. text-policy checks each repair’s UTF-8 length before writing it. Scalar scratch storage falls outside `output_bytes` and is bounded under `storage_bytes`. [`ordered_decomposition_with_scratch` in mod.rs](../../bounded-unicode/src/normalization/mod.rs) · [`replace` in rewrite.rs](../src/profile/rewrite.rs)

Pinned Unicode, Emoji and CLDR inputs control table versions and property coverage. Both crates forbid unsafe code and have no external runtime dependencies. The gate verifies checksums, regenerates tables byte for byte and checks Unicode normalization and grapheme conformance. It compares four categories and six binary properties per scalar against ICU4X when the cache is prepared and checks selected NFC repairs against `unicode-normalization` in workspace tests. [Unicode inputs and verification](../tools/README.md) · [`nfc_lines_and_count_units` in conformance.rs](../tests/conformance.rs)
