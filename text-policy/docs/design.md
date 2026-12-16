# Apply a text profile and read its result

Keep the original bytes if you need to show what the author typed or explain a refusal. Build or resolve a `Profile`, size a `Budget::for_max_input` cap from your maximum accepted input length, and call `evaluate`. [Rust quick start](../README.md#use-it-in-rust) · [Field profiles and rules](policies.md) · [Guarantees and sizing](guarantees.md) · [Ingress guard demo](../examples/ingress_guard_demo.rs) · [Resource profiler](../examples/resource_profile.rs)

```rust
use text_policy::{Budget, FieldId, Outcome, PackId, PolicyBuilder, Unit};

let profile = PolicyBuilder::new()
    .field(FieldId::PROSE_V1)
    .allow(PackId::LATIN_V1)
    .max_limit(Unit::Bytes, 4096)
    .compile()?;
let budget = Budget::for_max_input(4096);
let eval = profile.evaluate(draft, budget);
match eval.outcome() {
    Outcome::Pass(accepted) => use_text(accepted.as_str()),
    Outcome::Refuse(refused) => show_refusal(refused.deciding_refusal(), refused.attribution()),
    Outcome::Incomplete(exhaustion) => withhold(exhaustion),
}
```

The first decided refusal in `core@1` rule priority order wins. `evaluate` decodes ingress bytes (optionally stripping a leading byte-order mark when configured), runs selected pre-normalization repairs, and checks rejected rules before applying canonical normalization (NFC) if selected. It then re-checks the normalized candidate and applies length limits. Exhaustion of mandatory resources before a verdict yields `Outcome::Incomplete`, whereas exhaustion while collecting optional report sections leaves the admission verdict intact and marks those sections `SectionState::Incomplete`. A section that finds more entries than `ReportOptions` lets it keep is `SectionState::Truncated` and counts the rest in `omitted_findings` or `omitted_observations`; only `SectionState::Complete` lists everything. [`Profile::evaluate` in profile.rs](../src/profile.rs) · [`run_core` in evaluation.rs](../src/evaluation.rs) · [Rule order and match boundaries](policies.md#first-principles-rules)

Use `Profile::field("prose@1", PackId::LATIN_V1)` or `PolicyBuilder::new().field(FieldId::PROSE_V1).allow(PackId::LATIN_V1).compile()` to resolve a frozen field with a writing-system pack. Use `profile.resolved_policy().clone().into_builder()` (or `ResolvedPolicy::into_builder()`) to derive a customized policy: it retains the edition, rules, repertoire, ingress configuration, and limits as defaults, keeping the frozen field ID when the resolved rules and parameters still match the base field definition and clearing it only when changed away. [Field profiles](policies.md#field-profiles)

## Use the output

`Outcome::Pass(accepted)` provides an `Accepted` value bound to the resolved `PolicyIdentity`. `accepted.as_str()` and `accepted.into_cow()` borrow the input when the UTF-8 spelling stayed unchanged and own repaired or transcoded text otherwise. `accepted.ledger()` holds a coalesced `RepairLedger` whose `replay` method reproduces the accepted output from the decoded input and resolved policy. NFC can expand a spelling, for example U+0958 grows from three UTF-8 bytes to six. [`RepairLedger::replay` in ledger.rs](../src/ledger.rs) · [Canonical normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

To reuse scratch buffers across calls or evaluate multiple fields under one resource cap, register sources on an `Execution` and pass a `Workspace` to `evaluate_into` or `evaluate_into_with_requirements`. Drop the returned `Evaluation` before calling `workspace.reset()` so the next call reuses capacities without new heap growth. A `Workspace` retains its capacity until `release_storage()` is called, and mandatory scratch allocations are bounded by `working_storage_bytes`. [`Execution` in execution.rs](../src/execution.rs)

`Outcome::Refuse(refused)` carries `refused.deciding_refusal()` (the `(class, target, source)` tuple), `refused.reason()`, and `refused.attribution()` pointing back to the original input coordinates. Enable `ReportOptions::new().refused_candidate(true)` when you need `refused.diagnostic_candidate()` for diagnostics. [`Profile::evaluate_into` in profile.rs](../src/profile.rs) · [`evaluate_into_execution` in evaluation.rs](../src/evaluation.rs)

## Project spans and share an execution across fields

Enable `AdmissionRequirements::new().with_require_edit_map(true)` on a shared `Execution` when external mentions, links, or facets require forward byte-offset projection after repairs, and refuse `ProjectedSpan::Ambiguous` or `ProjectedSpan::Deleted` rather than shifting boundaries onto adjacent text. Treat `ProjectedSpan::Unavailable` (or a meter error from `EditMap::project_span`) as `Incomplete` so resource exhaustion never corrupts annotation ranges. [`project_span` in location.rs](../src/location.rs) · [Adapter seam tests](../tests/adapter_seam.rs)

```rust
use text_policy::{
    AdmissionRequirements, Budget, Execution, IngressConfig, Input, Outcome, PackId,
    PolicyBuilder, Profile, ProjectedSpan, ReportOptions, RuleId, Span, Workspace,
};

let policy = PolicyBuilder::new()
    .allow(PackId::LATIN_V1)
    .ingress(IngressConfig::strip_encoded_signature())
    .repair(RuleId::NON_NFC_V1)
    .build()?;
let profile = Profile::from_resolved_policy(policy)?;

let mut exec = Execution::new(Budget::for_max_input(1024));
let mut ws = Workspace::new();
exec.charge_input_bytes(16)?; // External facet metadata bytes
let scratch = exec.reserve_working_storage(256)?;

let body = exec.register_source(Input::utf8_bytes(b"\xEF\xBB\xBFe\xCC\x81 @alice"))?;
let title = exec.register_source(Input::str("Hello"))?;
let orig_id = body.id();

let req = AdmissionRequirements::new().with_require_edit_map(true);
let opts = ReportOptions::new().counts(false).findings(0).observations(0);
let eval = profile.evaluate_into_with_requirements(body, &mut exec, &mut ws, &req, &opts)?;
if let Outcome::Pass(accepted) = eval.outcome() {
    if let Some(map) = accepted.edit_map() {
        if let Some(span) = Span::new(orig_id, 7, 13) {
            match map.project_span(span, &mut exec.meter()) {
                Ok(ProjectedSpan::Exact(out)) => { /* safe to store out.start()..out.end() */ }
                Ok(ProjectedSpan::Ambiguous { .. } | ProjectedSpan::Deleted(_)) => { /* refuse facet */ }
                Ok(ProjectedSpan::Unavailable) | Err(_) => { /* fail closed to Incomplete */ }
            }
        }
    }
}
drop(eval);
ws.reset();
exec.charge_output_bytes(12)?;
exec.release_working_storage(scratch);

let title_eval = profile.evaluate_into(title, &mut exec, &mut ws, &opts)?;
```

See the full runnable ingress-guard demonstration for trap handling, `RepairLedger::replay`, mention projection, and multi-field isolation. [Ingress guard demo](../examples/ingress_guard_demo.rs)

## Locate a finding

In `"é\u{202E}x"`, RIGHT-TO-LEFT OVERRIDE spans `2..5` because `é` takes the first two UTF-8 bytes. `PolicyFinding` and `Refused::attribution()` point back to the original input (`Attribution::{Exact, Disjoint, Covering, Inserted, Unavailable}`) using zero-based, exclusive-end byte ranges (or UTF-16 code units when `Input::utf16_units` is supplied). Enable `ReportOptions::new().observations(cap)` to collect neutral `TextObservation` entries alongside policy findings.

Use `inspect_input` to decode and examine source bytes independently of publication rules, returning `MeasureOutcome::{Complete, InvalidEncoding, Incomplete}`. For lossless raw-byte diagnostics, `escape` formats original bytes using `\u{202E}` for non-ASCII/non-printing scalars and `\xFF` for malformed bytes. [`inspect_input` in evaluation.rs](../src/evaluation.rs) · [`escape` in lib.rs](../src/lib.rs)

## List the scripts a text uses

Call `scripts_present(input, budget)` to count the writing systems a text uses, from the pinned edition's `Script_Extensions` data. Each scalar counts once, under its whole value: a Thai letter under Thai, the Arabic comma under the seven scripts that share it. Common, Inherited and Unknown scalars, such as ASCII digits, spaces and unassigned code points, are not counted. To name a text's scripts, name those with an entry of their own and treat a shared entry as covered when it contains a named script. The call needs the `anatomy` feature and charges its budget like `inspect_input`. Writing-system packs answer a different question: whether a policy admits the text. [`scripts_present` in scripts.rs](../src/scripts.rs) · [ScriptExtensions.txt](../../bounded-unicode/tools/ucd-18.0.0/ScriptExtensions.txt)

## Choose a count

Use `measure_input` when you only need length counts without applying publication rules, or `measure_in` inside a shared `Execution`. Match the unit to the receiver's field. Both `measure_input` and `inspect_input` report the pinned `Edition`, which identifies the Unicode version used to count grapheme clusters. [`measure_input` in evaluation.rs](../src/evaluation.rs)

The example in the table is the woman scientist emoji: WOMAN (U+1F469) and MICROSCOPE (U+1F52C) joined by ZERO WIDTH JOINER (U+200D). Each emoji takes four UTF-8 bytes and two UTF-16 units, and the joiner takes three bytes and one unit.

| `Unit` | What it counts | `👩\u{200D}🔬` |
| --- | --- | ---: |
| `Bytes` | UTF-8 bytes | 11 |
| `Scalars` | Unicode code points representable as a Rust `char` | 3 |
| `Utf16Units` | 16-bit pieces of a UTF-16 encoding | 5 |
| `Graphemes` | Extended grapheme clusters, such as a base letter plus its accents | 1 |

A limit refusal returns `RefusalReason::MaxLimitExceeded(MaxLimitViolation)` or `RefusalReason::MinLimitNotMet(MinLimitViolation)` and populates `Report::limits()` with per-unit `LimitReport` entries. On a maximum failure, `fit_boundary()` returns `FitBoundary::FitsThrough(offset)` for a non-empty prefix that fits the limit at a grapheme boundary (for `Unit::Graphemes`) or a scalar boundary (otherwise), `FitBoundary::NoFit` when even the first unit exceeds the cap, or `FitBoundary::Unavailable` if prefix computation ran out of resources. Check any cut prefix again before submission. [Default grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)

## Set processing budgets

Default to `Budget::for_max_input(max_input_bytes)` sized from the largest input byte length your caller accepts; never pass an untrusted input's own length to `for_max_input`. Use `Budget::new()` when you need explicit custom or tight bounds. Treat `Outcome::Incomplete` as a decision to withhold publication. [Resource sizing guidance and benchmarks](guarantees.md#resource-sizing-guidance) · [Resource profiler](../examples/resource_profile.rs)

Mandatory admission (`input_bytes`, `output_bytes`, `working_storage_bytes`, `work`) is strictly isolated from optional reporting (`optional_work`, `optional_storage_bytes`, and `ReportOptions`). On one-shot `Profile::evaluate` and `inspect_input`, unset optional pools draw from whatever mandatory `work` and `working_storage_bytes` remain after admission is decided; on a shared `Execution`, unset optional pools default to `0` so optional diagnostics on one field never steal mandatory resources from another field.

| `Budget` field | What it bounds |
| --- | --- |
| `input_bytes` | Aggregate input intake in bytes (including adapter side charges) |
| `output_bytes` | Aggregate materialized output bytes and intermediate repair results |
| `working_storage_bytes` | Peak simultaneous engine-requested mandatory working storage in bytes |
| `work` | Mandatory processing across ingress decoding, scanning, repairs, rules, and output assembly |
| `optional_work` | Optional report sections (`counts`, `findings`, `observations`, `refused_candidate`, optional `edit_map`) |
| `optional_storage_bytes` | Optional report retention storage in bytes |

Any diagnostic candidate text returned with a refusal fits within `output_bytes`.

## Why the crate builds its own Unicode tables

An NFC iterator can consume and sort a long run of non-starters (scalars with a nonzero combining class) before yielding a scalar. text-policy charges for normalization work in advance and checks each repair’s UTF-8 length before writing it. Scalar scratch storage falls outside `output_bytes` and is bounded under `working_storage_bytes`. [`ordered_decomposition_with_scratch` in mod.rs](../../bounded-unicode/src/normalization/mod.rs) · [`replace` in rewrite.rs](../src/profile/rewrite.rs)

Pinned Unicode, Emoji and CLDR inputs control table versions and property coverage. Both crates forbid unsafe code and have no external runtime dependencies. The gate verifies checksums, regenerates tables byte for byte and checks Unicode normalization and grapheme conformance. It compares four categories and six binary properties per scalar against ICU4X when the cache is prepared and checks selected NFC repairs against `unicode-normalization` in workspace tests. [Unicode inputs and verification](../tools/README.md) · [`nfc_lines_and_count_units` in conformance.rs](../tests/conformance.rs)
