# Apply a text profile and read its result

Keep the original bytes if you need to show what the author typed or explain a refusal. Build or resolve a `Profile`, apply it to the draft, and use `result.output` only on `Verdict::Pass`. For YouTube tags, check and submit the array in the spelling you intend to use. [Rust quick start](../README.md#use-it-in-rust) · [Rule IDs and presets](policies.md) · [Check a YouTube tag array](consumers/youtube.md#tags)

```rust
use text_policy::{Profile, Rule, Unit};

let profile = Profile::builder()
    .reject(Rule::TagPayloads)
    .repair(Rule::NonNfc)
    .limit(Unit::Bytes, 4096)
    .build()?;
let result = profile.apply(draft, budget)?;
```

1. Bound the input bytes and validate UTF-8.
2. Apply selected CR and emoji repairs in that order.
3. Check every rejected rule on the resulting text. This guard runs before NFC so normalization cannot erase a reason to refuse.
4. Apply NFC if selected as a repair.
5. Check every rule on the candidate, then apply length limits and any destination checks.

`Pass` requires zero matches at the guard and on the candidate. At each check, the first matching rule in `Rule::ALL` decides and ends the pipeline. A failed repair reports `RepairConflict` with the affected source bytes. A repaired rule that still matches the candidate gives the same refusal with cause `StillMatches`. [Rule order and match boundaries](policies.md#first-principles-rules)

The source scan can check rules whose findings survive the repairs before NFC. When NFC leaves the spelling unchanged, the guard also covers the candidate's rejected rules. Shipped presets have an empty set of first-principles reject rules, so the guard costs them zero work. [`build` and `apply` in profile.rs](../src/profile.rs)

Use `Profile::named(id)` to resolve a preset. Call `into_builder()` to extend it, or call `.destination(id)` once on a builder. For example, reject `Rule::BidiControls` alongside the X preset's NFC repair and weighted count. Assurance covers the destination checks. [Preset IDs](policies.md#destination-presets)

Added rules on the Mastodon status preset currently apply only to the body. The preset counts the body and content warning together. To check the warning in Rust, extend `Profile::named("mastodon-content-warning")` with the same rules and pass the warning as the input text. For a warning saved in `warning.txt`, run `text-inspect --dest mastodon-content-warning --reject bidi-controls@1 warning.txt` to check for direction controls.

## Use the output

`output` borrows the draft when the spelling stays the same and owns the repaired text otherwise. Use `apply_to(draft, &mut buffer, budget)` in a loop to reuse a `String` for changed output. Read the returned `output` in either case. The buffer is scratch space and can contain partial text after exhaustion. NFC can expand a spelling, for example U+0958 grows from three UTF-8 bytes to six. [`apply_to` in profile.rs](../src/profile.rs) · [Canonical normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

A refusal during the final checks or counting can include a candidate for review. A rule refusal carries its deciding finding, including the source range and kind, even with a findings cap of zero. `scan.counts` describes valid original text and `counts` describes the candidate.

Use a dated preset ID to keep the same rules across releases. A short alias follows the latest preset. Record the returned ID and assurance if you need to explain or reproduce a decision. Results report the Unicode version used to count grapheme clusters. [Preset IDs](policies.md#destination-presets)

## Locate a finding

In `"é\u{202E}x"`, RIGHT-TO-LEFT OVERRIDE spans `2..5` because `é` takes the first two UTF-8 bytes. Findings and repairs point into the original input with zero-based, exclusive-end byte ranges. If a finding or repair spans text joined by a prior removal, its range covers the gap. `Finding.rule` identifies the matching rule and is `None` for inspection facts.

Use `inspect` to examine source bytes independently of publication rules. It resumes after malformed bytes. If the input budget cuts through a UTF-8 character, the scan leaves the unfinished character undecided. Use `escape` to print the original source order, including forms such as `\u{202E}` for scalars and `\xFF` for malformed bytes. [`inspect` and `escape` in lib.rs](../src/lib.rs)

## Choose a count

Use `measure` when you already have a Rust string and only need counts. Match the unit to the receiver's field. Both `measure` and `inspect` report the Unicode version, which identifies the rules used to count grapheme clusters. [`measure` and `inspect` in lib.rs](../src/lib.rs)

| `Unit` | What it counts | `👩\u{200D}🔬` |
| --- | --- | ---: |
| `Bytes` | UTF-8 bytes | 11 |
| `Scalars` | Unicode code points representable as a Rust `char` | 3 |
| `Utf16Units` | 16-bit pieces of a UTF-16 encoding | 5 |
| `Graphemes` | Extended grapheme clusters, such as a base letter plus its accents | 1 |

A limit failure reports the maximum, the amount over and the end byte of a fitting prefix in the candidate. Use `result.fitting_boundary(limit)` for a destination limit whose fitting prefix may be absent, such as a Mastodon body with an overlong warning. `limit.last_boundary` is a byte offset and is zero when no prefix fits. Ordinary limits cut at a complete grapheme cluster for grapheme counts and at a complete Unicode scalar for byte, scalar and UTF-16 counts. Destinations can define their own boundaries, such as a complete X URL or a complete YouTube tag. [Default grapheme boundaries](https://www.unicode.org/reports/tr29/tr29-49.html#Grapheme_Cluster_Boundaries)

## Set processing budgets

Treat `Incomplete` as a decision to withhold publication. It takes precedence if a budget runs out during the checks, even when the scanned prefix already has findings. Read `scan.utf8` separately to see what the source scan established about the encoding.

| `Budget` field | What it bounds |
| --- | --- |
| `input_bytes` | Bytes available to the operation |
| `work` | Processing across scanning, repairs and destination rules |
| `findings` | Retained findings. Omitted findings are counted, and a cap of zero still yields a verdict. |
| `output_bytes` | Bytes in a candidate and each intermediate repair result |
