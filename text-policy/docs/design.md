# Apply a text profile and read its result

Keep the original bytes if you need to show what the author typed or explain a refusal. Build or resolve a `Profile`, apply it to the draft, and submit `result.output` and any `result.output_context` only on `Verdict::Pass`. [Rust quick start](../README.md#use-it-in-rust) · [Rule IDs and presets](policies.md)

```rust
use text_policy::{Profile, Rule, Unit};

let profile = Profile::builder()
    .reject(Rule::TagPayloads)
    .repair(Rule::NonNfc)
    .limit(Unit::Bytes, 4096)
    .build()?;
let result = profile.apply(draft, budget)?;
```

The first decided refusal wins as the profile validates the input and ranges, fills in the destination's empty context when omitted, checks each field in destination order, and runs cross-field checks before assembling passing output. The input cap must cover the Mastodon warning and any raw warning bytes must be valid UTF-8 before the body scan starts. Each field runs its selected repairs in order, checks rejected rules before NFC, applies NFC, checks the candidate, then applies its limits. A rule check decides once no selected rule earlier in `Rule::ALL` can still match. Exhaustion before a verdict gives `Incomplete` and exhaustion while collecting report details leaves the verdict intact. [Rule order and match boundaries](policies.md#first-principles-rules)

Use `Profile::field("prose@1", Pack::Latin)` to resolve a frozen field with a writing-system pack and `Profile::named(id)` to resolve a destination preset. Call `profile.limit(unit, max)` to cap the result length while keeping the selected ID. The lowest cap for each unit applies. Use `into_builder()` to extend the rules. It keeps the selected packs, rules and limits and drops the frozen field ID. `Preset::destination_assurance` describes the evidence for the destination checks. [Field profiles](policies.md#field-profiles) · [Preset IDs](policies.md#destination-presets)

Use `ProfileInput::with_context` to attach Bluesky facet ranges, a Mastodon warning or quote flag, or explicit YouTube tag ranges. Supplying a context with another preset or with a profile that has no destination returns `Error::ContextMismatch`. [Bluesky](consumers/bluesky.md#check-the-facet-ranges) · [Mastodon](consumers/mastodon.md) · [YouTube](consumers/youtube.md#tags)

## Use the output

`output` borrows the draft when the spelling stays the same and owns the repaired text otherwise. Use `apply_to(draft, &mut buffer, budget)` in a loop to reuse a `String` for changed output. Read the returned `output` in either case. The buffer is scratch space and can contain partial text after exhaustion. NFC can expand a spelling, for example U+0958 grows from three UTF-8 bytes to six. [`apply_to` in profile.rs](../src/profile.rs) · [Canonical normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

`OutputContext::MastodonStatus` carries the candidate warning and quote flag. `OutputContext::BlueskyFacets` carries facet ranges in the candidate. `OutputContext::YouTubeTagRanges` carries candidate ranges for explicit tag input or a repaired LF-delimited list. Slice `output` at each range to recover the tag array, including empty tags or tags with embedded LF. For an unchanged LF-delimited list, split `output` at LF as you did for the input.

A refusal during the final checks or counting can include examined candidate fields for review. A rule refusal gives the deciding rule, match kind and field even with a findings cap of zero. Read `result.refusal_source` for the original byte range. It can be `None` if the work budget runs out while finding the full match range or mapping it to the original bytes. `scan.counts` describes the main input and `counts` describes `output`. When the destination uses a different measurement, `destination_length` gives its unit and count, such as X's weighted count or Mastodon's combined count. Ordinary length limits apply to the main output.

Use a dated preset ID to keep the same rules across releases. A short alias follows the latest preset. Record the returned ID and Unicode version if you need to reproduce a decision. [Preset IDs](policies.md#destination-presets)

## Locate a finding

In `"é\u{202E}x"`, RIGHT-TO-LEFT OVERRIDE spans `2..5` because `é` takes the first two UTF-8 bytes. Findings and repairs point into the original text identified by `SourceText`, with zero-based, exclusive-end byte ranges. `SourceText::YouTubeTag(index)` gives the zero-based tag index and its range starts at byte zero of that tag. If a finding or repair spans text joined by a prior removal, its range covers the gap. `Finding.rule` identifies the matching rule and is `None` for inspection facts.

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

A limit failure reports the maximum, the amount over and, when available, the end byte of a fitting prefix in the returned output. The prefix fits that limit, contains text after the destination's edge trimming and ends at an allowed boundary at or before the point where counting the full draft first exceeds the limit. Cutting can change whether a URL is recognized, so a later prefix can also fit. Check the prefix again before submission.

Use `result.fitting_boundary(limit)` to read the offset and `result.fitting_boundary_unavailable(limit)` to tell whether the offset was unavailable. If the count stops after crossing a limit, `result.unavailable_limit_count()` gives the unit and maximum. Cuts end at a grapheme boundary in the returned text when the unit or destination counts graphemes and at a Unicode scalar boundary otherwise. Destinations can further restrict cuts to boundaries such as the end of a complete X URL or YouTube tag. [Default grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)

## Set processing budgets

Treat `Incomplete` as a decision to withhold publication. Read `scan.utf8` to see what the source scan established about the encoding and `result.findings_complete()` to learn whether the work finished collecting findings.

A proven pass keeps its candidate when work runs out during report counting. In that case `result.counts` is unavailable, and `result.output` is still ready to use. Byte limits use the candidate's byte length directly.

Each work unit pays for a bounded amount of processing. The inspector reads stdin until EOF or the input cap, with one byte of lookahead to detect overflow.

| `Budget` field | What it bounds |
| --- | --- |
| `input_bytes` | Input intake in bytes |
| `work` | Processing across scanning, repairs, destination rules and output assembly |
| `findings` | Retained findings. Omitted findings are counted, and a cap of zero still yields a verdict. |
| `output_bytes` | Bytes in the assembled candidate, including the Mastodon warning, and in each intermediate repair result for an individual field |

Each field has the full `output_bytes` allowance for repair scratch and all fields share the work budget. Any text returned with a refusal fits within the output cap.

## Why the crate builds its own Unicode tables

An NFC iterator can consume and sort a long run of non-starters (scalars with a nonzero combining class) before yielding a scalar. text-policy charges for normalization work in advance and checks each repair’s UTF-8 length before writing it. Scalar scratch storage falls outside the output cap. [`ordered_decomposition` in mod.rs](../../bounded-unicode/src/normalization/mod.rs) · [`replace` in rewrite.rs](../src/profile/rewrite.rs)

Pinned Unicode, Emoji and CLDR inputs control table versions and property coverage. Both crates forbid unsafe code and have no external runtime dependencies. The gate verifies checksums, regenerates tables byte for byte and checks Unicode normalization and grapheme conformance. It compares four categories and six binary properties per scalar against ICU4X when the cache is prepared and checks selected NFC repairs against `unicode-normalization` in workspace tests. [Unicode inputs and verification](../tools/README.md) · [`nfc_lines_and_count_units` in conformance.rs](../tests/conformance.rs)
