# Apply a text profile and read its result

Keep the original bytes if you need to show what the author typed or explain a refusal. Build or resolve a `Profile` and apply it to the draft. [Rust quick start](../README.md#use-it-in-rust) · [Field profiles and rules](policies.md)

```rust
use text_policy::{Profile, Rule, Unit};

let profile = Profile::builder()
    .reject(Rule::TagPayloads)
    .repair(Rule::NonNfc)
    .limit(Unit::Bytes, 4096)
    .build()?;
let result = profile.apply(draft, budget)?;
```

The first decided refusal wins. The profile validates the input, runs the selected repairs scheduled before canonical normalization (NFC), and checks rejected rules. It then applies NFC if selected, checks the candidate and applies its limits. A rule check decides once no selected rule earlier in `Rule::ALL` can still match. Exhaustion before a verdict gives `Incomplete` and exhaustion while collecting report details leaves the verdict intact. [Rule order and match boundaries](policies.md#first-principles-rules)

Use `Profile::field("prose@1", Pack::Latin)` to resolve a frozen field with a writing-system pack. Call `profile.limit(unit, max)` to cap the result length while keeping the selected ID. The lowest cap for each unit applies. Use `into_builder()` to extend the rules. It keeps the selected packs, rules and limits and drops the frozen field ID. [Field profiles](policies.md#field-profiles)

## Use the output

`output` is present on a pass. It borrows the draft when the spelling stays the same and owns the repaired text otherwise. Use `apply_to(draft, &mut buffer, budget)` in a loop to reuse a `String` for changed output. Read the returned `output` in either case. The buffer is scratch space and can contain partial text after exhaustion. NFC can expand a spelling, for example U+0958 grows from three UTF-8 bytes to six. [`apply_to` in profile.rs](../src/profile.rs) · [Canonical normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

A refusal during the final checks or counting can include `refused_candidate` and `refused_candidate_context` for diagnostics. A rule refusal gives the deciding rule, match kind and field even with a findings cap of zero. Read `result.refusal_source` for the original byte range. It can be `None` if the work budget runs out while finding the full match range or mapping it to the original bytes. `scan.counts` describes the input and `counts` describes the candidate.

## Locate a finding

In `"é\u{202E}x"`, RIGHT-TO-LEFT OVERRIDE spans `2..5` because `é` takes the first two UTF-8 bytes. Findings and repairs point into the original text identified by `SourceText`, with zero-based, exclusive-end byte ranges. If a finding or repair spans text joined by a prior removal, its range covers the gap. `Finding.rule` identifies the matching rule and is `None` for inspection facts.

Use `inspect` to examine source bytes independently of publication rules. It resumes after malformed bytes. If the input budget cuts through a UTF-8 character, the scan leaves the unfinished character undecided. Use `escape` to print the original source order, including forms such as `\u{202E}` for scalars and `\xFF` for malformed bytes. [`inspect` and `escape` in lib.rs](../src/lib.rs)

## Choose a count

Use `measure` when you already have a Rust string and only need counts. Match the unit to the receiver's field. Both `measure` and `inspect` report the Unicode version, which identifies the rules used to count grapheme clusters. [`measure` and `inspect` in lib.rs](../src/lib.rs)

The example in the table is the woman scientist emoji: WOMAN (U+1F469) and MICROSCOPE (U+1F52C) joined by ZERO WIDTH JOINER (U+200D). Each emoji takes four UTF-8 bytes and two UTF-16 units, and the joiner takes three bytes and one unit.

| `Unit` | What it counts | `👩\u{200D}🔬` |
| --- | --- | ---: |
| `Bytes` | UTF-8 bytes | 11 |
| `Scalars` | Unicode code points representable as a Rust `char` | 3 |
| `Utf16Units` | 16-bit pieces of a UTF-16 encoding | 5 |
| `Graphemes` | Extended grapheme clusters, such as a base letter plus its accents | 1 |

A limit failure reports the maximum, the amount over and, when available, the end byte of a fitting prefix in `refused_candidate`. The prefix fits that limit and ends at an allowed boundary at or before the point where counting the full draft first exceeds the limit. Check the prefix again before submission.

Use `result.fitting_boundary(limit)` to read the offset and `result.fitting_boundary_unavailable(limit)` to tell whether the offset was unavailable. If the count stops after crossing a limit, `result.unavailable_limit_count()` gives the unit and maximum. Cuts end at a grapheme boundary in the returned text when the unit counts graphemes and at a Unicode scalar boundary otherwise. [Default grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)

## Set processing budgets

Treat `Incomplete` as a decision to withhold publication. Read `scan.utf8` to see what the source scan established about the encoding and `result.findings_complete()` to learn whether the work finished collecting findings.

A proven pass keeps its candidate when work runs out during report counting. In that case `result.counts` is unavailable, and `result.output` is still ready to use. Byte limits use the candidate's byte length directly.

Each work unit pays for a bounded amount of processing. The inspector reads stdin until EOF or the input cap, with one byte of lookahead to detect overflow.

| `Budget` field | What it bounds |
| --- | --- |
| `input_bytes` | Input intake in bytes |
| `work` | Processing across scanning, repairs, rules and output assembly |
| `findings` | Retained findings. Omitted findings are counted, and a cap of zero still yields a verdict. |
| `output_bytes` | Bytes in the candidate and in each intermediate repair result |

Any text returned with a refusal fits within the output cap.

## Why the crate builds its own Unicode tables

An NFC iterator can consume and sort a long run of non-starters (scalars with a nonzero combining class) before yielding a scalar. text-policy charges for normalization work in advance and checks each repair’s UTF-8 length before writing it. Scalar scratch storage falls outside the output cap. [`ordered_decomposition` in mod.rs](../../bounded-unicode/src/normalization/mod.rs) · [`replace` in rewrite.rs](../src/profile/rewrite.rs)

Pinned Unicode, Emoji and CLDR inputs control table versions and property coverage. Both crates forbid unsafe code and have no external runtime dependencies. The gate verifies checksums, regenerates tables byte for byte and checks Unicode normalization and grapheme conformance. It compares four categories and six binary properties per scalar against ICU4X when the cache is prepared and checks selected NFC repairs against `unicode-normalization` in workspace tests. [Unicode inputs and verification](../tools/README.md) · [`nfc_lines_and_count_units` in conformance.rs](../tests/conformance.rs)
