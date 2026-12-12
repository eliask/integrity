# Apply a text profile and read its result

Keep the original bytes if you need to show what the author typed or explain a refusal. Build or resolve a `Profile`, apply it to the draft, and use `result.output` only on `Verdict::Pass`. For a destination preset, the field guide says what to submit; YouTube tags, for example, are sent as the original array. [Rust quick start](../README.md#use-it-in-rust) · [Rule IDs and presets](policies.md)

```rust
use text_policy::{Edit, Policy, Profile, Unit};

let profile = Profile::builder()
    .check(Policy::HiddenContent)
    .edit(Edit::ToNfc)
    .limit(Unit::Bytes, 4096)
    .build()?;
let result = profile.apply(draft, budget)?;
```

The profile converts line endings, removes selected content, then applies Unicode Normalization Form C (NFC). Limits and checks apply to the text that would be submitted. When several checks refuse, the first check in the policy table supplies the reason. A check whose verdict and finding are guaranteed to stay the same can refuse before editing if it has precedence. If an edit conflicts, a check that refuses the text entering that edit supplies the refusal reason. [Policy table](policies.md#custom-checks-and-edits) · [`build` and `apply` in profile.rs](../src/profile.rs)

## Use the output

`output` borrows the draft when the spelling stays the same and owns the edited text otherwise. Use `apply_to(draft, &mut buffer, budget)` in a loop to reuse a `String` for changed output. Read the returned `output` in either case. The buffer is scratch space and can contain partial text after exhaustion. NFC can expand a spelling, for example U+0958 grows from three UTF-8 bytes to six. [`apply_to` in profile.rs](../src/profile.rs) · [Canonical normalization](https://www.unicode.org/reports/tr15/tr15-58.html#Stable_Code_Points)

An early refusal, malformed UTF-8, edit conflict or exhausted budget gives no candidate. A refusal after editing or counting can include a candidate for review. A check refusal carries its deciding finding, including the source range and kind, even with a findings cap of zero. Other refusals identify a destination rule or give one or more exceeded limits. `scan.counts` describes valid original text and `counts` describes the candidate.

Use a dated preset ID to keep the same rules across releases. A short alias follows the latest preset. Record the returned ID and assurance if you need to explain or reproduce a decision. Results report the Unicode version used to count grapheme clusters. [Preset IDs](policies.md#destination-presets)

## Locate a finding

In `"é\u{202E}x"`, RIGHT-TO-LEFT OVERRIDE spans `2..5` because `é` takes the first two UTF-8 bytes. Findings and edit records point into the original input with zero-based, exclusive-end byte ranges. If a finding or an edit spans text joined by a prior removal, its range covers the gap.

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
| `work` | Processing across scanning, edits and destination rules |
| `findings` | Retained findings. Omitted findings are counted, and a cap of zero still yields a verdict. |
| `output_bytes` | Bytes in a candidate and each intermediate edit result |
