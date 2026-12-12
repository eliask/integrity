# Inspect and check text in Rust

Text that looks right can still contain malformed UTF-8, characters that hide or reorder what a reader sees, or a spelling that a destination counts differently. Use `inspect` to see what the original bytes contain. To check text before publishing, apply a `Profile` built from this crate's rules or a dated preset for a destination field, use `result.output` only when the verdict is `Pass`, and follow the destination guide for what to submit.

## What a result guarantees

- **The original bytes stay the reference.** Inspection changes nothing. Findings and edit records point into the original input by byte range, malformed UTF-8 is reported where it occurs and the scan continues, and `escape` prints the source in printable ASCII, such as `\u{202E}` for a direction override and `\xFF` for a malformed byte.
- **Inspection flags what it finds.** Within its budgets, it flags every control, format and white-space character, including ordinary spaces and line feeds, and every bidirectional control, joiner, variation selector, default-ignorable or private-use character, tag character, noncharacter and unassigned code point. It also marks tag sequences, emoji and hard line breaks. The findings cap sets how many it returns.
- **A refusal carries its reason.** A check refusal includes its deciding finding and source range even when the findings cap is zero, and omitted findings are counted. An exceeded limit gives its unit, the excess and, if a prefix fits, where that prefix ends in the output.
- **Edits are recorded or refused.** Edits run in a fixed order: line endings, emoji removal, then NFC. Each change is recorded against the original bytes, and checks and limits apply to the result. Emoji removal refuses rather than guess when a match covers only part of a grapheme cluster or a deletion would create a new emoji.
- **Counts name their unit.** Choose UTF-8 bytes, Unicode scalars (one Rust `char` each), UTF-16 units, or grapheme clusters, which group a letter with its accents. Results give the Unicode version, 18.0.0.
- **Work is bounded.** Budgets bound input and processing, and for a profile the output bytes, including each intermediate edit. Running out yields `Incomplete`, which never counts as a pass. The findings cap limits only what is kept, not the verdict.
- **A rule ID keeps its meaning.** A change to what a rule accepts, where its findings start and end, how it counts or what it outputs gets a new ID, and presets are dated.

The crate has no runtime dependencies, and its Unicode tables are generated from checked copies of the Unicode data. [Rust API guide](docs/design.md) · [Unicode inputs](tools/README.md)

## Checks and edits

Combine these with length limits in `Profile::builder()`, which rejects duplicate and redundant rules. [Rule details](docs/policies.md#custom-checks-and-edits)

| Rule | What it does |
| --- | --- |
| `hidden-content@1` | Refuses Unicode tag payloads, which encode ASCII in invisible characters, except in valid emoji flags and legacy language tags. |
| `no-emoji@1`, `remove-emoji@1` | Refuses or removes Emoji 18 spellings, including flag tag sequences, some unqualified forms and joiner sequences of recognized emoji. Registered text-presentation pairs such as `☺\u{FE0E}` pass. |
| `no-bidi-controls@1` | Refuses Unicode direction controls such as overrides and isolates. |
| `no-invisible@1` | Refuses format and default-ignorable characters, with exceptions for listed emoji, registered emoji variation pairs, valid flags and joiners needed for Persian or Indic spelling (RFC 5892). |
| `no-controls@1` | Refuses every Unicode control character (`Cc`). |
| `text-controls@1` | Allows TAB, LF and CRLF and refuses other Unicode control characters. |
| `no-styled-alphanumerics@1` | Refuses styled compatibility characters such as 𝐀 and ①. |
| `assigned-text@1` | Refuses private-use scalars, unassigned scalars and noncharacters. |
| `nfc@1`, `to-nfc@1` | `nfc@1` refuses text not in Normalization Form C (NFC), such as `e\u{301}`. `to-nfc@1` rewrites it to the composed `é`. |
| `lf@1`, `to-lf@1` | `lf@1` refuses a carriage return (CR), alone or before a line feed (LF). `to-lf@1` replaces either with one LF. |
| `single-line@1` | Refuses any hard line break, including LF, CR, vertical tab, form feed, NEXT LINE and the Unicode line and paragraph separators. |

## Use it in Rust

With Rust 1.95 or newer, add the crate to your project's `Cargo.toml`, adjusting the path to your checkout.

```toml
[dependencies]
text-policy = { path = "../integrity/text-policy" }
```

```rust
use text_policy::{Budget, Edit, Policy, Profile, Unit, Verdict};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 20,
        output_bytes: 4096,
    };
    let profile = Profile::builder()
        .check(Policy::HiddenContent)
        .edit(Edit::ToNfc)
        .limit(Unit::Graphemes, 280)
        .build()?;
    let result = profile.apply("Cafe\u{301} at noon", budget)?;
    if let (Verdict::Pass, Some(text)) = (result.verdict, result.output) {
        println!("{text}");
    }
    Ok(())
}
```

Run it from the repository root with `cargo run --locked -p text-policy --example check_text`. It prints `Café at noon` with the accent composed. For a destination, use `Profile::preset("bluesky-post@2026-12")?` instead of the builder. Call `text_policy::inspect(input, budget)` for the findings in raw bytes without rules, or `measure` for counts alone. [Rust API guide](docs/design.md) · [Rule IDs and presets](docs/policies.md)

## Inspect a file

From the repository root, run the following command with your file in place of `copied.txt` to see counts, findings and the escaped source.

```sh
cargo run --locked -p text-policy --bin text-inspect -- --detail copied.txt
```

Replace `--detail` with `--json` for a structured report, or with `--profile to-nfc@1 --write` to print normalized text only when it passes. Use `compare BEFORE AFTER` to find the first byte where two files differ.

- `target code-bidi` refuses literal controls that can reorder source code as displayed, while escaped spellings pass.
- `target terminal` lists what pasting the bytes into a terminal could do.
- `target hn` lists changes and uncertainties for a Hacker News title, story body, comment, profile or URL.

[Inspector guide](docs/inspector.md)

## Destination presets

A dated preset fixes the local rules for one submission field; counts-only presets just validate UTF-8 and report counts. Each preset names its source, from a pinned implementation to observed behavior, and the table records how it was checked. Use the dated ID for a fixed rule; the alias follows the latest. [Preset table](docs/policies.md#destination-presets) · [Conformance results](docs/policies.md#destination-conformance)

- [X](docs/consumers/x.md): normalizes to NFC and allows 280 weighted characters. A recognized URL costs 23, a recognized emoji sequence 2, and other characters 1 or 2 by Unicode value. Refuses empty text and U+FEFF, U+FFFE and U+FFFF. Matches twitter-text 3.1.0 on 24 weight and validity cases and 108 URL cases.
- [Bluesky](docs/consumers/bluesky.md): both 300 grapheme clusters and 3,000 UTF-8 bytes, keeping the spelling as typed. Checks that supplied link, mention and hashtag byte ranges are nonempty, do not overlap and fall on Unicode scalar boundaries within the text.
- [Mastodon](docs/consumers/mastodon.md): the stock limit of 500 weighted grapheme clusters, shared by the body and content warning, with a separate warning-only preset. A recognized URL in the body costs 23, and a remote mention counts as its local `@name`. An approximation: against Mastodon 5.0.1, 10 of 794 cases differ, 3 of them in the verdict.
- [Discourse](docs/consumers/discourse.md): English-default limits in Unicode scalars on the title or Markdown as the server cleans it, so supply cleaned text. Titles take 15–255 (2–255 for private messages). Bodies allow 32,000 and need 20 after further cleanup, or 10 for private messages.
- [Zulip](docs/consumers/zulip.md): scalars as the send API stores them. A message loses trailing white space and initial line feeds, takes 10,000 and refuses empty text and U+0000. A topic is trimmed at both ends, takes 60 and refuses controls and noncharacters.
- [MediaWiki](docs/consumers/mediawiki.md): 255 UTF-8 bytes and the default title syntax on the cleaned local page key, without namespace or section.
- [Telegram](docs/consumers/telegram.md): literal Bot API text within 32,768 raw UTF-8 bytes and 1–4,096 scalars after cleanup. Photo captions share the byte cap, allow 0–1,024 scalars, and keep nonbreaking spaces in cleanup.
- [YouTube](docs/consumers/youtube.md): a nonempty title of up to 100 scalars, and no angle brackets in title or description. Descriptions take 5,000 bytes. Tag lists allow 500 scalars, counting separators and quotes around tags with spaces, and refuse duplicates and other tags YouTube is known to drop.
- [GitHub](docs/consumers/github.md): budgets from observed behavior. Issue titles are nonblank, without CR or LF and within 256 bytes. Issue and pull request bodies take 65,536 scalars on create, and issue bodies 262,144 bytes on a REST edit. Pull request titles and comments report counts only, since their REST schemas specify no limit.
- [Hacker News](docs/consumers/hacker-news.md): draft budgets of 80 UTF-16 units for nonblank titles, conservative for an unstated unit, and 3,799 bytes for Show, Ask and Tell bodies. Comments, profiles and URLs report counts only.
- [LinkedIn](docs/consumers/linkedin.md): a draft budget of 3,000 UTF-16 units on post commentary in LinkedIn's `little` syntax, since the current API leaves its unit unspecified. Comments report counts only.

[Unicode table maintenance](tools/README.md) · [Redistribution notices](src/normalization/LICENSES.md)
