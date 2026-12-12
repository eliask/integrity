# Inspect and check text in Rust

Text that looks right can still contain malformed UTF-8, characters that hide or reorder what a reader sees, or a spelling that a destination counts differently. Use `inspect` to see what the original bytes contain. To check text before publishing, apply a `Profile` built from this crate's rules or a dated preset for a destination field, use `result.output` only when the verdict is `Pass`, and follow the destination guide for what to submit.

## First-principles rules

Use `reject` to refuse a match or `repair` to change it where a repair is available. Set length limits separately. The profile bounds the input, applies selected repairs in order, and checks every rejected rule before any NFC repair. This check is the guard. The output must pass every selected rule. [Repair order and match boundaries](docs/policies.md#first-principles-rules)

| Rule | Matches | Repair |
| --- | --- | --- |
| `tag-payloads@1` | Invisible Unicode tag payloads outside valid flag sequences and legacy language tags | |
| `emoji@1` | Emoji 18 spellings, including flags and recognized joiner sequences | Remove the matched grapheme clusters |
| `bidi-controls@1` | Direction controls such as overrides and isolates | |
| `invisibles@1` | Format and default-ignorable characters outside listed emoji, registered emoji variation pairs, valid flags and joiner contexts needed for Persian and Indic spelling | |
| `controls@1` | Unicode control characters (`Cc`) | |
| `controls-except-tab-lf@1` | Unicode control characters other than TAB, LF and CRLF | |
| `styled-alphanumerics@1` | Styled compatibility characters such as 𝐀 and ① | |
| `private-use@1` | Private-use scalars (`Co`) | |
| `unassigned@1` | Unassigned scalars (`Cn`), including noncharacters | |
| `non-nfc@1` | Segments outside Unicode Normalization Form C (NFC), such as `e\u{301}` | Normalize to NFC |
| `cr@1` | A carriage return (CR), alone or followed by a line feed (LF) | Replace with one LF |
| `line-breaks@1` | Hard line breaks, including vertical tab, form feed, NEXT LINE and the Unicode line and paragraph separators | |
| `paste-debris@1` | Soft hyphen, zero-width space, word joiner and U+FEFF | Delete each match |
| `space-variants@1` | U+00A0, U+2000–U+200A, U+202F and U+205F | Replace each with one ASCII space |
| `hyphen-variants@1` | U+2010 HYPHEN and U+2011 NON-BREAKING HYPHEN | Replace each with `-` |
| `line-end-whitespace@1` | Horizontal whitespace before a hard line break or at the end of the field | Delete each run |
| `outer-whitespace@1` | Leading and trailing Unicode `White_Space` | Trim the edges |
| `repeated-spaces@1` | Runs of two or more horizontal whitespace characters | |

## Use it in Rust

With Rust 1.95 or newer, add the crate to your project's `Cargo.toml`, adjusting the path to your checkout.

```toml
[dependencies]
text-policy = { path = "../integrity/text-policy" }
```

```rust
use text_policy::{Budget, Profile, Rule, Unit, Verdict};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 20,
        output_bytes: 4096,
    };
    let profile = Profile::builder()
        .reject(Rule::TagPayloads)
        .repair(Rule::NonNfc)
        .limit(Unit::Graphemes, 280)
        .build()?;
    let result = profile.apply("Cafe\u{301} at noon", budget)?;
    if let (Verdict::Pass, Some(text)) = (result.verdict, result.output) {
        println!("{text}");
    }
    Ok(())
}
```

Run it from the repository root with `cargo run --locked -p text-policy --example check_text`. It prints `Café at noon` with the accent composed. For a destination, use `Profile::named("bluesky-post@2026-12")?` instead of the builder. Call `text_policy::inspect(input, budget)` for the findings in raw bytes without rules, or `measure` for counts alone. [Rust API guide](docs/design.md) · [Rule IDs and presets](docs/policies.md)

## What a result guarantees

- Inspection preserves the original bytes and resumes after malformed UTF-8. Findings and repairs point to the original input. Use `escape` to read source order, including `\u{202E}` for a direction override and `\xFF` for a malformed byte.
- A refusal gives its deciding reason even when the findings cap is zero.
- Budgets bound input, work and output. Exhaustion gives `Incomplete`. An exceeded length limit names its unit and, when available, the end of a fitting prefix.

The crate has no runtime dependencies. Results identify the Unicode version used for counts. [Rust API guide](docs/design.md) · [Unicode inputs](tools/README.md)

## Inspect a file

From the repository root, run the following command with your file in place of `copied.txt` to see counts, findings and the escaped source.

```sh
cargo run --locked -p text-policy --bin text-inspect -- --detail copied.txt
```

Replace `--detail` with `--json` for a structured report, or with `--repair non-nfc@1 --write` to print normalized text only when it passes. Use `compare BEFORE AFTER` to find the first byte where two files differ.

- `target code-bidi` refuses literal controls that can reorder source code as displayed, while escaped spellings pass.
- `target terminal` lists what pasting the bytes into a terminal could do.
- `target hn` lists changes and uncertainties for a Hacker News title, story body, comment, profile or URL.

[Inspector guide](docs/inspector.md)

## Destination presets

A dated preset fixes the local rules for one submission field. Counts-only presets validate UTF-8 and report counts. Resolve a preset with `Profile::named(id)` and extend it with `into_builder()`. The assurance covers the destination checks. [Preset table](docs/policies.md#destination-presets) · [Conformance results](docs/policies.md#destination-conformance)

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
